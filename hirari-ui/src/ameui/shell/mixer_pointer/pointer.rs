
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

    #[test]
    fn master_fader_hit_area_spans_the_wide_master_strip() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;

        // The master fader is 78 units into a 144-unit strip. At this x a
        // naive 63-unit column calculation would incorrectly hit column N+1.
        let x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;
        let handled = app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 80.0));

        assert!(handled);
        assert!(app.master_gain.get() > 1.7);
    }

    #[test]
    fn mixer_fader_pan_and_master_drag_commit_once_or_cancel() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track_id = core.add_audio_track();
        assert_ne!(track_id, 0);
        app.refresh_arrange_state(&core);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        assert_eq!(columns[0].1.id, track_id);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let master_x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;
        let gestures = [
            (
                MixerDragTarget::TrackFader(track_id),
                [
                    (2.0 + 28.0 * scale, 90.0),
                    (2.0 + 28.0 * scale, 225.0),
                    (2.0 + 28.0 * scale, 380.0),
                    (2.0 + 28.0 * scale, 540.0),
                ],
            ),
            (
                MixerDragTarget::TrackPan(track_id),
                [
                    (2.0 + 24.0 * scale, 57.0),
                    (2.0 + 29.0 * scale, 57.0),
                    (2.0 + 44.0 * scale, 57.0),
                    (2.0 + 53.0 * scale, 57.0),
                ],
            ),
            (
                MixerDragTarget::MasterFader,
                [
                    (master_x, 90.0),
                    (master_x, 225.0),
                    (master_x, 380.0),
                    (master_x, 540.0),
                ],
            ),
        ];
        for (target, [first, second, third, last]) in gestures {
            let before = core.mixer_drag_value(target).unwrap();
            let history = core.undo_depth();
            let redo = core.redo_depth();
            for (phase, (x, y)) in [
                (CanvasPointerPhase::Down, first),
                (CanvasPointerPhase::Moved, second),
                (CanvasPointerPhase::Cancelled, last),
            ] {
                assert!(app.on_mixer_pointer(pointer(phase, x, y)));
                assert_eq!(core.undo_depth(), history);
                assert_eq!(core.redo_depth(), redo);
                if phase == CanvasPointerPhase::Moved {
                    assert_ne!(core.mixer_drag_value(target), Some(before));
                }
            }
            assert_eq!(core.mixer_drag_value(target), Some(before));
            for (phase, (x, y)) in [
                (CanvasPointerPhase::Down, first),
                (CanvasPointerPhase::Moved, second),
                (CanvasPointerPhase::Moved, third),
            ] {
                assert!(app.on_mixer_pointer(pointer(phase, x, y)));
                assert_eq!(core.undo_depth(), history);
            }
            let last_preview = core.mixer_drag_value(target);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, last.0, last.1)));
            let after = core.mixer_drag_value(target);
            assert_ne!(after, Some(before));
            assert_ne!(
                after, last_preview,
                "the release position is the final value"
            );
            assert_eq!(core.undo_depth(), history + 1);
            core.undo();
            assert_eq!(core.mixer_drag_value(target), Some(before));
            core.redo();
            assert_eq!(core.mixer_drag_value(target), after);
        }
    }

    #[test]
    fn mixer_drag_reports_live_telemetry() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let track_id = core.add_audio_track();
        assert_ne!(track_id, 0);
        app.refresh_arrange_state(&core);
        let tracks = app.tracks.get();
        let columns = mixer_columns(&tracks);
        assert_eq!(columns[0].1.id, track_id);
        let scale = 1.6_f64;
        app.mixer_canvas_scale_x = scale as f32;
        app.mixer_canvas_height = 700.0;
        let name = columns[0].1.name.to_uppercase();
        let fader_x = 2.0 + 28.0 * scale;
        let master_x = 2.0 + (columns.len() as f64 * 63.0 + 78.0) * scale;

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, fader_x, 90.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, fader_x, 225.0)));
        let fader_status = app.status.get();
        assert!(
            fader_status.starts_with(&format!("FADER {name} ")),
            "unexpected fader telemetry: {fader_status}"
        );
        assert!(fader_status.ends_with(" dB"));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, fader_x, 225.0)));

        let pan_x = 2.0 + 44.0 * scale;
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, pan_x, 57.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, 2.0 + 24.0 * scale, 57.0)));
        let pan_status = app.status.get();
        assert!(
            pan_status.starts_with(&format!("PAN {name} ")),
            "unexpected pan telemetry: {pan_status}"
        );
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, pan_x, 57.0)));

        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, master_x, 90.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, master_x, 225.0)));
        assert!(app.status.get().starts_with("MASTER FADER "));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, master_x, 225.0)));
    }

    #[test]
    fn linked_fader_drag_moves_only_linked_by_the_same_delta_and_undoes_once() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for volume in [0.5, 0.8, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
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
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);

        // Link A and B through their real LK chips; C stays unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.5, 0.8, 0.3]);

        // Drag A's fader: B follows by the same delta, C never moves,
        // and the whole gesture is exactly one undo entry.
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 350.0)));
        assert_eq!(core.undo_depth(), depth);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(a), gain(b), gain(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "linked B must follow A's delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "one undo restores the primary and the linked partner together"
        );
        core.redo();
        assert_eq!([gain(a), gain(b), gain(c)], after);

        // Unlink B: the next A drag leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        // Release at a different height than the first drag ended at,
        // so A's net change is nonzero (a no-net-change release
        // records no undo entry by design).
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 450.0)));
        assert_ne!(gain(a), before[0]);
        assert_eq!(gain(b), before[1], "unlinked B must stop following A");
        assert_eq!(gain(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(gain(a), before[0]);

        // Re-link B and cancel a drag mid-flight: both previews roll
        // back and no history entry is recorded.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 350.0)));
        assert_ne!(gain(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Cancelled, x, 350.0)));
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "cancel restores the primary and the linked partner"
        );
        assert_eq!(core.undo_depth(), depth);
    }

    #[test]
    fn linked_pan_drag_moves_only_linked_by_the_same_delta_and_undoes_once() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for pan in [0.0, 0.25, -0.5] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            core.set_track_pan(id, pan);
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
        // The pan rail spans local x 22..56 mapped to -1..1, so 39 is center.
        let pan_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Link A and B through their real LK chips; C stays unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!([pan(a), pan(b), pan(c)], [0.0, 0.25, -0.5]);

        // Drag A's pan right: B follows by the same delta, C never
        // moves, and the whole gesture is exactly one undo entry.
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_eq!(core.undo_depth(), depth);
        assert_ne!(pan(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        let after = [pan(a), pan(b), pan(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "linked B must follow A's pan delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [pan(a), pan(b), pan(c)],
            before,
            "one undo restores the primary and the linked partner together"
        );
        core.redo();
        assert_eq!([pan(a), pan(b), pan(c)], after);

        // A drag past the rail's right end clamps the partner at 1.0
        // instead of overshooting; the left end clamps at -1.0.
        core.set_track_pan(b, 0.8);
        assert_eq!(pan(b), 0.8);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 56.0), 57.0)));
        assert!((pan(a) - 1.0).abs() < 0.0001, "A reaches the right extreme");
        assert_eq!(pan(b), 1.0, "B clamps at the right extreme");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);
        core.redo();
        assert_eq!(pan(b), 1.0);

        core.set_track_pan(b, -0.8);
        assert_eq!(pan(b), -0.8);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 22.0), 57.0)));
        assert!((pan(a) + 1.0).abs() < 0.0001, "A reaches the left extreme");
        assert_eq!(pan(b), -1.0, "B clamps at the left extreme");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);

        // Unlink B: the next A pan drag leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        // Release away from the press position so A's net change is
        // nonzero (a no-net-change release records no undo entry).
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 30.0), 57.0)));
        assert_ne!(pan(a), before[0]);
        assert_eq!(pan(b), before[1], "unlinked B must stop following A");
        assert_eq!(pan(c), before[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(pan(a), before[0]);

        // Re-link B and cancel a drag mid-flight: both previews roll
        // back and no history entry is recorded.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        core.set_track_pan(b, 0.25);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_ne!(pan(b), before[1], "the linked preview must be live");
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Cancelled,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert_eq!(
            [pan(a), pan(b), pan(c)],
            before,
            "cancel restores the primary and the linked partner"
        );
        assert_eq!(core.undo_depth(), depth);

        // Membership changed after press cannot change this gesture's
        // reach: partners were captured at Down, so the removed B
        // still follows and the added C does not.
        core.set_track_pan(b, 0.0);
        let before = [pan(a), pan(b), pan(c)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, a, 39.0),
            57.0
        )));
        app.mixer_linked_tracks.set(vec![a, c]);
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Moved,
            pan_x(&app, a, 48.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, a, 50.0), 57.0)));
        let after = [pan(a), pan(b), pan(c)];
        let delta_a = after[0] - before[0];
        assert!(delta_a.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - delta_a).abs() < 0.0001,
            "captured partner B must still follow: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(
            after[2], before[2],
            "late-linked C must not join this gesture"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([pan(a), pan(b), pan(c)], before);
    }

    #[test]
    fn linked_fader_drag_on_saturated_stack_primary_moves_partners_by_applied_delta_only() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for volume in [0.8, 0.5, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            ids.push(id);
        }
        // A is a Track Stack member at multiplier 0.5: its applied
        // gain caps at 2.0 * 0.5 = 1.0 while requested values reach
        // ~2.0, and its live applied value is the 0.8 base scaled.
        let primary_raw = ids[0];
        assert!(core.upsert_track_stack(1, "Group", &[primary_raw], 0.5, false));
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
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        assert_eq!([gain(a), gain(b), gain(c)], [0.4, 0.5, 0.3]);

        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Unsaturated region: requested and applied deltas coincide,
        // so B follows A's applied delta exactly, in one undo entry.
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(a), gain(b), gain(c)];
        let applied_delta = after[0] - before[0];
        assert!(applied_delta.abs() > 0.05, "the drag must actually move A");
        assert!(
            ((after[1] - before[1]) - applied_delta).abs() < 0.0001,
            "unsaturated: B must follow A's applied delta: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(a), gain(b), gain(c)], before);

        // Saturated press: requesting 2.0 through the 0.5 stack pins
        // the applied gain at the 1.0 cap (base clamped at 2.0).
        assert!(core.set_volume(a, 2.0));
        assert_eq!(gain(a), 1.0, "applied gain saturates at 2.0 * 0.5");
        assert!(core.set_volume(b, 0.5));
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        // Down/Move/Up all request gains well above the 1.0 cap
        // (y=90 requests ~1.9): the primary's applied gain never
        // moves, so the applied delta is zero throughout and B
        // must not follow the requested-space delta.
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 90.0)));
        assert_eq!(gain(a), 1.0, "the Down preview saturates at the cap");
        assert_eq!(
            gain(b),
            before[1],
            "saturated preview must not move the partner"
        );
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Moved, x, 110.0)));
        assert_eq!(gain(a), 1.0);
        assert_eq!(gain(b), before[1], "the partner preview stays put");
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 90.0)));
        assert_eq!(
            [gain(a), gain(b), gain(c)],
            before,
            "in saturation neither the primary's applied gain nor the partner moves"
        );
        assert_eq!(
            core.undo_depth(),
            depth,
            "no applied change anywhere records no history"
        );

        // Crossing into saturation: press unsaturated (applied 0.8),
        // release beyond the cap (applied 1.0). B moves by the
        // applied delta (+0.2), not the requested delta (~+1.1).
        assert!(core.set_volume(a, 0.8));
        assert_eq!(gain(a), 0.8);
        let before = [gain(a), gain(b), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 90.0)));
        let after = [gain(a), gain(b), gain(c)];
        let applied_delta = after[0] - before[0];
        assert!(
            applied_delta > 0.05 && applied_delta < 0.5,
            "applied delta stops at the cap: {applied_delta}"
        );
        assert!(
            ((after[1] - before[1]) - applied_delta).abs() < 0.0001,
            "crossing: B must follow the applied delta only: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(a), gain(b), gain(c)], before);
    }
