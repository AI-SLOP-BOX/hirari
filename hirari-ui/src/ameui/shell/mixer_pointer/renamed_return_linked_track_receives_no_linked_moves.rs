

    #[test]
    fn renamed_return_linked_track_receives_no_linked_moves() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            ids.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = ids
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let link_chip = |app: &HirariAmeApp, id: u32| {
            let column = column_of(app, id) as f64;
            (
                2.0 + (column * 63.0 + (MIXER_LINK_CHIP_LEFT + MIXER_LINK_CHIP_RIGHT) / 2.0)
                    * scale,
                mixer_link_chip_top(true) + MIXER_LINK_CHIP_HEIGHT / 2.0,
            )
        };
        let fader_x =
            |app: &HirariAmeApp, id: u32| 2.0 + (column_of(app, id) as f64 * 63.0 + 28.0) * scale;
        let pan_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        // M/S centers: local 13/30 on the y 21..=39 row.
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_button = |app: &mut HirariAmeApp, id: u32, local: f64| {
            let x = button_x(app, id, local);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        let muted = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.muted)
        };
        let solo = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.solo)
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Link A and B while B is still a plain channel strip.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Rename B to a return name: by the name-based classification
        // it is now a return strip — no usable LK chip (the press
        // cannot even unlink it), yet the id stays in the link set.
        assert!(core.set_track_name(b, "Room Verb"));
        app.refresh_arrange_state(&core);
        let renamed = app
            .tracks
            .get()
            .iter()
            .find(|track| track.id == b)
            .expect("renamed track is in the mirror")
            .clone();
        assert_eq!(renamed.name, "Room Verb");
        assert!(is_mixer_return(&renamed), "B now classifies as a return");
        let (chip_x, chip_y) = link_chip(&app, b);
        assert!(
            !app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_x, chip_y)),
            "the LK chip hit-test refuses returns"
        );
        assert_eq!(
            app.mixer_linked_tracks.get(),
            vec![a, b],
            "the refused chip cannot unlink B; the id remains in the set"
        );

        // Fader: A drags alone; the renamed return receives nothing.
        let before = [gain(a), gain(b), gain(c)];
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(a), before[0], "A itself moves");
        assert_eq!(gain(b), before[1], "renamed return must not follow fader");
        assert_eq!(gain(c), before[2]);

        // Pan: same exclusion.
        let before = [pan(a), pan(b), pan(c)];
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        assert_ne!(pan(a), before[0], "A itself pans");
        assert_eq!(pan(b), before[1], "renamed return must not follow pan");
        assert_eq!(pan(c), before[2]);

        // Mute/solo: the original exclusion, still unified.
        press_button(&mut app, a, 13.0);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(true), Some(false), Some(false)],
            "renamed return must not follow linked mute"
        );
        press_button(&mut app, a, 30.0);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c)],
            [Some(true), Some(false), Some(false)],
            "renamed return must not follow linked solo"
        );

        // Carry direction: dragging/toggling the renamed return
        // itself stays single-strip — A does not follow it either.
        let before = [gain(a), gain(b)];
        let x = fader_x(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(b), before[1], "B itself moves");
        assert_eq!(gain(a), before[0], "A must not follow the return's drag");

        let before = [pan(a), pan(b)];
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, b, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, b, 50.0), 57.0)));
        assert_ne!(pan(b), before[1], "B itself pans");
        assert_eq!(pan(a), before[0], "A must not follow the return's pan");

        // Unmute A first so B's own toggle is distinguishable.
        press_button(&mut app, a, 13.0);
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(false)]);
        press_button(&mut app, b, 13.0);
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(true)],
            "the return's own toggle stays single-strip"
        );
    }

    #[test]
    fn send_drag_restores_the_exact_route_on_cancel_and_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let room_x = 2.0 + 12.0 * scale;
        let delay_x = 2.0 + 40.0 * scale;
        let routes = || {
            let json = core.audio_routes_json();
            let routes: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let before = routes();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0]["pre_fader"], true);
        let depth = core.undo_depth();
        let press = 67.0;

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, room_x, press + 30.0)));
        assert!(routes().is_empty());
        assert_eq!(core.undo_depth(), depth);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, room_x, press + 30.0)));
        assert_eq!(routes(), before);
        assert_eq!(core.undo_depth(), depth);

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        for y in [press - 12.0, press - 24.0, press - 30.0] {
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, room_x, y)));
            assert_eq!(core.undo_depth(), depth);
            assert_eq!(routes()[0]["pre_fader"], true);
        }
        // Commit even when release repeats the final preview value.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, room_x, press - 30.0)));
        let after = routes();
        assert_eq!(after[0]["gain"], 0.75);
        assert_eq!(after[0]["pre_fader"], true);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(routes(), before);

        // A separate preview on the inactive B slot preserves the redo branch.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, delay_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, delay_x, press - 15.0)));
        assert_eq!(routes().len(), 2);
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Cancelled,
            delay_x,
            press - 15.0
        )));
        assert_eq!(routes(), before);
        assert_eq!(core.redo_depth(), 1);
        core.redo();
        assert_eq!(routes(), after);

        // The release event can cross the movement threshold on its own.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, delay_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, delay_x, press - 15.0)));
        assert_eq!(routes().len(), 2);
        assert_eq!(
            core.begin_mixer_send_drag(source, delay).unwrap().gain(),
            0.25
        );
        assert_eq!(core.undo_depth(), depth + 2);
        core.undo();
        assert_eq!(routes(), after);

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, room_x, press)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, room_x, press)));
        assert!(routes().is_empty());
        core.undo();
        assert_eq!(routes(), after);
    }

    #[test]
    fn send_pre_post_chip_toggles_core_route_and_label_state() {
        fn tap(
            tracks: &[crate::ui_shared::arrange_model::ArrangeTrack],
            core: &std::rc::Rc<HirariCore>,
            source: u32,
            slot: usize,
        ) -> (f32, bool) {
            // The exact state the paint reads to spell the chip label.
            compute_strip_sends(tracks, Some(core))
                .into_iter()
                .find(|summary| summary.track_id == source)
                .map(|summary| summary.gains[slot])
                .expect("source strip summary")
        }

        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        assert!(core.set_send_route(source, delay, 0.5, false, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let (a_left, a_right) = mixer_send_chip_local_x(0);
        let (b_left, b_right) = mixer_send_chip_local_x(1);
        let chip_a_x = 2.0 + (a_left + a_right) / 2.0 * scale;
        let chip_b_x = 2.0 + (b_left + b_right) / 2.0 * scale;
        let chip_y = (MIXER_SEND_CHIP_TOP + MIXER_SEND_CHIP_BOTTOM) / 2.0;
        let routes = || {
            let routes: Vec<serde_json::Value> =
                serde_json::from_str(&core.audio_routes_json()).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let send_to = |dest: u32| {
            routes()
                .into_iter()
                .find(|route| route["destination_id"] == dest)
                .expect("live send route")
        };
        let depth = core.undo_depth();
        app.transport_feedback.set(None);
        assert_eq!(tap(&app.tracks.get(), &core, source, 0), (0.25, true));
        assert_eq!(tap(&app.tracks.get(), &core, source, 1), (0.5, false));

        // PRE -> POST on slot A, label state flips with the core tap.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(send_to(room)["pre_fader"], false);
        assert_eq!(send_to(room)["gain"], 0.25);
        assert_eq!(core.undo_depth(), depth + 1);
        assert_eq!(app.transport_feedback.get(), None);
        assert_eq!(tap(&app.tracks.get(), &core, source, 0), (0.25, false));
        // A chip press is click-only: it arms no level drag.
        assert!(!app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, chip_a_x, chip_y + 10.0)));
        assert_eq!(send_to(room)["gain"], 0.25);

        // POST -> PRE on slot B.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_b_x, chip_y)));
        assert_eq!(send_to(delay)["pre_fader"], true);
        assert_eq!(send_to(delay)["gain"], 0.5);
        assert_eq!(core.undo_depth(), depth + 2);
        assert_eq!(tap(&app.tracks.get(), &core, source, 1), (0.5, true));

        // And back on A, undoably.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(send_to(room)["pre_fader"], true);
        assert_eq!(core.undo_depth(), depth + 3);
        core.undo();
        assert_eq!(send_to(room)["pre_fader"], false);
    }

    #[test]
    fn send_pre_post_chip_refuses_when_locked_and_when_inactive() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let source = core.add_audio_track();
        let room = core.add_aux_track();
        let delay = core.add_aux_track();
        assert_ne!(source, 0);
        assert_ne!(room, 0);
        assert_ne!(delay, 0);
        assert!(core.set_send_route(source, room, 0.25, true, true));
        app.refresh_arrange_state(&core);
        let scale = 1.6;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let (a_left, a_right) = mixer_send_chip_local_x(0);
        let (b_left, b_right) = mixer_send_chip_local_x(1);
        let chip_a_x = 2.0 + (a_left + a_right) / 2.0 * scale;
        let chip_b_x = 2.0 + (b_left + b_right) / 2.0 * scale;
        let chip_y = (MIXER_SEND_CHIP_TOP + MIXER_SEND_CHIP_BOTTOM) / 2.0;
        let room_route = || {
            let routes: Vec<serde_json::Value> =
                serde_json::from_str(&core.audio_routes_json()).unwrap();
            routes
                .into_iter()
                .filter(|route| route["send"] == true)
                .collect::<Vec<_>>()
        };
        let before = room_route();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0]["pre_fader"], true);
        let depth = core.undo_depth();

        // Arrange lock: consumed, reported, and the tap does not move.
        app.arrange_locked.set(true);
        app.transport_feedback.set(None);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_a_x, chip_y)));
        assert_eq!(room_route(), before);
        assert_eq!(core.undo_depth(), depth);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Toggle send pre-fader FAILED")
        );

        // Inactive slot: there is no live send to re-tap, so the engine
        // refuses and the refusal is reported instead of silently
        // inventing a disabled route.
        app.arrange_locked.set(false);
        app.transport_feedback.set(None);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, chip_b_x, chip_y)));
        assert_eq!(room_route(), before);
        assert_eq!(core.undo_depth(), depth);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Toggle send pre-fader FAILED")
        );
    }

    #[test]
    fn unlinked_mute_solo_toggles_report_engine_refusal() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.refresh_arrange_state(&core);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let column_of = |app: &HirariAmeApp, id: u32| {
            mixer_columns(&app.tracks.get())
                .iter()
                .position(|(_, track)| track.id == id)
                .expect("track has a column")
        };
        // M/S centres: local 13/30 on the y 21..=39 row (linked-toggle
        // test geometry).
        let press = |app: &mut HirariAmeApp, id: u32, local: f64| {
            let x = 2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale;
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly, like the linked-toggle test:
        // a bare core edit below moves the engine without refreshing
        // the app mirror.
        let flags = |id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| (track.muted, track.solo))
        };

        // Live unlinked toggles apply and stay silent: engine_checked
        // reports only on failure, like the record-arm sibling.
        app.transport_feedback.set(None);
        press(&mut app, first, 13.0);
        assert_eq!(flags(first), Some((true, false)));
        assert_eq!(app.transport_feedback.get(), None);
        press(&mut app, first, 30.0);
        assert_eq!(flags(first), Some((true, true)));
        assert_eq!(app.transport_feedback.get(), None);

        // The second strip leaves the engine while its mirror row
        // stays: the unlinked solo refusal must report like the
        // linked toggle's checked setters, not vanish.
        assert!(core.remove_track(second));
        app.transport_feedback.set(None);
        press(&mut app, second, 30.0);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Solo track FAILED")
        );
        assert_eq!(flags(second), None);

        // Same for mute on the first strip once it leaves the engine.
        assert!(core.remove_track(first));
        app.transport_feedback.set(None);
        press(&mut app, first, 13.0);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Mute track FAILED")
        );
        assert_eq!(flags(first), None);
    }

    #[test]
    fn fader_drag_undo_restores_the_unscaled_stack_gain() {
        let context = StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_volume(track, 0.8));
        assert!(core.upsert_track_stack(1, "Group", &[track], 0.5, false));
        let target = MixerDragTarget::TrackFader(track);
        let before = core.mixer_drag_value(target).unwrap();
        assert_eq!(before, 0.4);
        let history = core.undo_depth();

        assert_eq!(core.preview_mixer_drag(target, 1.5), Some(1.0));
        assert_eq!(core.undo_depth(), history);
        assert!(core.finish_mixer_drag(target, before, 0.7));
        assert_eq!(core.undo_depth(), history + 1);
        core.undo();
        assert_eq!(core.mixer_drag_value(target), Some(0.4));
        assert!(core.set_track_stack_gain(1, 1.0));
        assert_eq!(core.mixer_drag_value(target), Some(0.8));
    }

    #[test]
    fn desk_mix_fits_narrow_window_without_scrolling() {
        use ame_ui::view::{ViewKind, ViewNode};

        fn canvas_id(node: &ViewNode) -> Option<ame_ui::view::ViewId> {
            if matches!(&node.kind, ViewKind::Canvas { canvas_id } if canvas_id == "mixer_dock") {
                return Some(node.id);
            }
            node.children.iter().find_map(canvas_id)
        }

        // (tracks, window width, expected scale): 13 tracks fit a 900px
        // window at ~93%; the former 18-track @1024 setup fits at ~80%
        // (fit_percent 79) instead of overflowing at the old 120% floor.
        // Both scales are below 1.15, so the M/S/R buttons and insert
        // chips only appear because the desk canvas is tall (>= 300px).
        for (track_count, window_width, expected_scale) in [(13, 900, 0.93), (18, 1024, 0.80)] {
            let context = StateContext::default();
            let app = create_app(&context, None, None);
            let core = app.core.clone().unwrap();
            let mut first_track = 0;
            for _ in 0..track_count {
                let track_id = core.add_audio_track();
                assert_ne!(track_id, 0);
                if first_track == 0 {
                    first_track = track_id;
                }
            }
            app.show_genesis.set(false);
            app.workspace_screen.set("MIXER".to_owned());
            app.refresh_arrange_state(&core);
            let viewport = ame_ui::app::Viewport {
                width: window_width,
                height: 600,
            };
            let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
            harness.set_full_bleed(true).unwrap();
            harness.resize(viewport).unwrap();
            let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
            let [_x, _y, width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
            assert!(
                (width - f64::from(window_width)).abs() <= 8.0,
                "canvas {width} must fit the {window_width}px window without scrolling"
            );
            assert!(
                height >= 300.0,
                "desk canvas height {height} must take the height-gated full layout"
            );
            let _ = harness.capture_snapshot().unwrap();
            let scale = f64::from(harness.app().mixer_canvas_scale_x);
            assert!(
                (scale - expected_scale).abs() < 0.02,
                "scale {scale} must be ~{expected_scale} at {track_count} tracks / {window_width}px"
            );
            assert!(scale < 1.15, "fit scale must be below the old full gate");
            let columns = harness
                .app()
                .tracks
                .with(|tracks| mixer_columns(tracks).len());
            assert_eq!(columns, track_count as usize);
            let master_x = 2.0 + (columns as f64 * 63.0 + 78.0) * scale;
            assert!(
                master_x < f64::from(window_width),
                "Master at {master_x} must be reachable without scrolling"
            );
            // The M button on the first strip (local x 6..=20, y 21..=39)
            // toggles mute at fit scale.
            let mute_x = 2.0 + 13.0 * scale;
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Down,
                    mute_x,
                    30.0,
                    Default::default(),
                )
                .unwrap());
            let muted = harness.app().tracks.with(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.id == first_track)
                    .map(|track| track.muted)
            });
            assert_eq!(muted, Some(true), "M button must toggle mute at fit scale");
            // The Master fader drags at fit scale, without any scrolling.
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Down,
                    master_x,
                    80.0,
                    Default::default(),
                )
                .unwrap());
            assert!(harness.app().master_gain.get() > 1.7);
            assert!(harness
                .canvas_pointer(
                    "mixer_dock",
                    CanvasPointerPhase::Up,
                    master_x,
                    80.0,
                    Default::default(),
                )
                .unwrap());
        }
    }

    #[test]
    fn narrow_mix_keeps_full_channel_width_and_scrolls_to_the_master() {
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
        // 30 tracks at 1024px: fit is ~50%, below the 78% floor, so the
        // desk keeps 78% strips and scrolls horizontally to Master.
        for _ in 0..30 {
            assert_ne!(core.add_audio_track(), 0);
        }
        app.show_genesis.set(false);
        app.workspace_screen.set("MIXER".to_owned());
        app.refresh_arrange_state(&core);
        let viewport = ame_ui::app::Viewport {
            width: 1024,
            height: 900,
        };
        let mut harness = ame_ui::testing::UiTestHarness::new(app, viewport).unwrap();
        harness.set_full_bleed(true).unwrap();
        harness.resize(viewport).unwrap();
        let id = canvas_id(&harness.tree().root).expect("the full mixer is visible");
        let [x, y, width, height] = harness.layout_metrics(id).unwrap().bounds.map(f64::from);
        assert!(width > f64::from(viewport.width));
        assert!(
            (width - 1591.0).abs() <= 8.0,
            "canvas {width} must be the 78% floor width for 30 tracks"
        );
        let before = harness.capture_snapshot().unwrap();
        let scale = f64::from(harness.app().mixer_canvas_scale_x);
        assert!(
            (scale - 0.78).abs() < 0.02,
            "scale {scale} must sit on the 78% floor when fit is below it"
        );
        let columns = harness
            .app()
            .tracks
            .with(|tracks| mixer_columns(tracks).len());
        let distance = width - f64::from(viewport.width);
        assert!(harness
            .scroll_at(x + 12.0, y + height / 2.0, -distance, 0.0, false)
            .unwrap());
        let after = harness.capture_snapshot().unwrap();
        assert_ne!(before, after, "the visible channels must move");
        let master_x = 2.0 + (columns as f64 * 63.0 + 78.0) * scale;
        assert!(master_x - distance < f64::from(viewport.width));
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Down,
                master_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        assert!(harness.app().master_gain.get() > 1.7);
        assert!(harness
            .canvas_pointer(
                "mixer_dock",
                CanvasPointerPhase::Up,
                master_x,
                80.0,
                Default::default(),
            )
            .unwrap());
        // This harness version reuses retained layout on full-bleed clicks
        // even when the click replaces the view tree. Native redraw checks
        // tree identity before reusing, so exercise the toggle with reuse off.
        harness.set_full_bleed(false).unwrap();
        let controls = harness
            .find_button("mixer.controls.toggle")
            .expect("channel controls button");
        assert!(harness.click_button(controls).unwrap());
        assert!(harness.app().show_native_mixer_controls.get());
        assert!(canvas_id(&harness.tree().root).is_none());
    }
