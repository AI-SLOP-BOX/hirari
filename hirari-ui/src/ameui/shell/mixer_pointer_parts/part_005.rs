

    #[test]
    fn linked_mute_toggle_flips_the_set_in_one_undo_and_unlink_stops_it() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            ids.push(id);
        }
        let aux = core.add_aux_track();
        assert_ne!(aux, 0);
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let column_id = |id: u32| {
            columns
                .iter()
                .find(|(_, track)| id == track.id)
                .map(|(_, track)| track.id)
                .expect("added track is a mixer column")
        };
        let (a, b, c, aux) = (
            column_id(ids[0]),
            column_id(ids[1]),
            column_id(ids[2]),
            column_id(aux),
        );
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
        // M/S/R centers: local 13/30/47 on the y 21..=39 row.
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_mute = |app: &mut HirariAmeApp, id: u32| {
            let x = button_x(app, id, 13.0);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly: a bare `core.undo()` below
        // moves the engine without refreshing the app mirror.
        let muted = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.muted)
        };

        // Link A and B through their real LK chips; C and the aux
        // return stay unlinked.
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!(
            [
                muted(&app, a),
                muted(&app, b),
                muted(&app, c),
                muted(&app, aux)
            ],
            [Some(false), Some(false), Some(false), Some(false)]
        );

        // Press A's M: the whole set mutes in exactly one undo entry.
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [
                muted(&app, a),
                muted(&app, b),
                muted(&app, c),
                muted(&app, aux)
            ],
            [Some(true), Some(true), Some(false), Some(false)],
            "linked B mutes with A; unlinked C and the return stay live"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(false)],
            "one undo unmutes the set together"
        );
        core.redo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(true), Some(true)]);

        // Pressing the partner strip toggles the set back off.
        let depth = core.undo_depth();
        press_mute(&mut app, b);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(false), Some(false), Some(false)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(true), Some(true)]);
        core.redo();
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(false)]);

        // Mixed set: the pressed strip's flip is the target for all,
        // and undo restores each strip's own prior state.
        assert!(core.set_mute_checked(b, true));
        app.refresh_arrange_state(&core);
        assert_eq!([muted(&app, a), muted(&app, b)], [Some(false), Some(true)]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(true), Some(true)],
            "A's flip (to muted) is applied identically, not flipped per strip"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [muted(&app, a), muted(&app, b)],
            [Some(false), Some(true)],
            "undo restores the exact mixed prior states"
        );
        core.redo();

        // A return id in the set is inert in both directions: a
        // linked press does not reach it, and its own M press
        // carries nothing to the set.
        assert!(core.set_mute_checked(aux, true));
        app.refresh_arrange_state(&core);
        app.mixer_linked_tracks.set(vec![a, b, aux]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, aux)],
            [Some(false), Some(false), Some(true)],
            "the return partner is not toggled by the linked press"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        let depth = core.undo_depth();
        press_mute(&mut app, aux);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, aux)],
            [Some(false), Some(false), Some(false)],
            "the return's own toggle stays single-strip"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        app.mixer_linked_tracks.set(vec![a, b]);

        // Unlink B: the next A press leaves B alone.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let depth = core.undo_depth();
        press_mute(&mut app, a);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(true), Some(false), Some(false)],
            "unlinked B must stop following A"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(muted(&app, a), Some(false));

        // A never-linked strip keeps the plain single toggle.
        let depth = core.undo_depth();
        press_mute(&mut app, c);
        assert_eq!(
            [muted(&app, a), muted(&app, b), muted(&app, c)],
            [Some(false), Some(false), Some(true)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
    }

    #[test]
    fn linked_solo_toggle_solos_the_group_without_unsoloing_others() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
        let mut ids = Vec::new();
        for _ in 0..4 {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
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
        let button_x = |app: &HirariAmeApp, id: u32, local: f64| {
            2.0 + (column_of(app, id) as f64 * 63.0 + local) * scale
        };
        let press_solo = |app: &mut HirariAmeApp, id: u32| {
            let x = button_x(app, id, 30.0);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 30.0)));
        };
        // Read the core truth directly: a bare `core.undo()` below
        // moves the engine without refreshing the app mirror.
        let solo = |_app: &HirariAmeApp, id: u32| {
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.solo)
        };
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);

        // The engine is solo-in-place: C is already soloed before
        // the linked toggle, and that state must survive it.
        assert!(core.set_solo_checked(c, true));
        app.refresh_arrange_state(&core);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)]
        );

        // Press A's S: the group solos identically in one undo
        // entry; C's pre-existing solo is not cleared.
        let depth = core.undo_depth();
        press_solo(&mut app, a);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(true), Some(true), Some(true), Some(false)],
            "linked solo matches mute semantics and never unsolos the desk"
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)],
            "one undo unsolos only the linked group"
        );
        core.redo();

        // Pressing the partner's S unsolos the group; C stays solo.
        let depth = core.undo_depth();
        press_solo(&mut app, b);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(false), Some(true), Some(false)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([solo(&app, a), solo(&app, b)], [Some(true), Some(true)]);
        // The press below flips the mirror snapshot, so sync it to
        // the core state the bare undo just restored.
        app.refresh_arrange_state(&core);

        // Unlink B: the next A press is single-strip again.
        let (x_chip, y_chip) = link_chip(&app, b);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x_chip, y_chip)));
        assert_eq!(app.mixer_linked_tracks.get(), vec![a]);
        let depth = core.undo_depth();
        press_solo(&mut app, a);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(true), Some(true), Some(false)],
            "unlinked B must stop following A"
        );
        assert_eq!(core.undo_depth(), depth + 1);

        // A never-linked strip keeps the plain single toggle.
        let depth = core.undo_depth();
        press_solo(&mut app, d);
        assert_eq!(
            [solo(&app, a), solo(&app, b), solo(&app, c), solo(&app, d)],
            [Some(false), Some(true), Some(true), Some(true)]
        );
        assert_eq!(core.undo_depth(), depth + 1);
    }

    #[test]
    fn linked_set_does_not_survive_project_load_but_relinks_in_new_project() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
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
        let gain = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackFader(id))
                .unwrap()
        };
        let pan = |id: u32| {
            core.mixer_drag_value(MixerDragTarget::TrackPan(id))
                .unwrap()
        };
        // Project A: four tracks at known volumes/pans, middle two linked.
        let mut added = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5), (0.6, 0.1)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let map_ids = |columns: &[(usize, &crate::ui_shared::arrange_model::ArrangeTrack)],
                       added: &[u32]| {
            added
                .iter()
                .map(|id| {
                    columns
                        .iter()
                        .find(|(_, track)| *id == track.id)
                        .map(|(_, track)| track.id)
                        .expect("added track is a mixer column")
                })
                .collect::<Vec<u32>>()
        };
        let a_ids = map_ids(&columns, &added);
        // Link the middle two: after a load the allocator restarts
        // low (past the bootstrap id), so B reuses these ids.
        let (a, b) = (a_ids[1], a_ids[2]);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);
        let generation_a = mixer_link_load_generation(&core).expect("envelope generation");

        // Load project B through the same commit point the UI's New
        // transition drives (`new_project` bumps the core load
        // generation and restarts the track-id allocator, so B's
        // tracks reuse A's ids).
        core.new_project();
        let generation_b = mixer_link_load_generation(&core).expect("envelope generation");
        assert!(generation_b > generation_a);
        let mut added = Vec::new();
        for (volume, pan_value) in [(0.5, 0.0), (0.8, 0.25), (0.3, -0.5), (0.6, 0.1)] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            core.set_track_pan(id, pan_value);
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let b_ids = map_ids(&columns, &added);
        // Track ids restart per project: B carries strips with A's
        // linked ids — the stale-set collision this test guards.
        let find_id = |want: u32| {
            b_ids
                .iter()
                .copied()
                .find(|id| *id == want)
                .expect("B reuses A's linked track id")
        };
        let (ba, bb) = (find_id(a), find_id(b));
        let bc = b_ids
            .iter()
            .copied()
            .find(|id| *id != ba && *id != bb)
            .expect("B has a bystander track");

        // The stale press: a pan drag on B's same-id strip moves only
        // itself, and capturing clears the stale set.
        let before_pan = [pan(ba), pan(bb), pan(bc)];
        let depth = core.undo_depth();
        assert!(app.on_mixer_pointer(pointer(
            CanvasPointerPhase::Down,
            pan_x(&app, ba, 39.0),
            57.0
        )));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, pan_x(&app, ba, 50.0), 57.0)));
        assert_ne!(pan(ba), before_pan[0], "the pressed strip itself moves");
        assert_eq!(
            pan(bb),
            before_pan[1],
            "stale-linked B strip must not follow"
        );
        assert_eq!(pan(bc), before_pan[2]);
        assert_eq!(core.undo_depth(), depth + 1);
        assert_eq!(
            app.mixer_linked_tracks.get(),
            Vec::<u32>::new(),
            "the stale-generation set is cleared at capture"
        );
        core.undo();
        assert_eq!(pan(ba), before_pan[0]);

        // Within project B the chips link again and mirror normally.
        for id in [ba, bb] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![ba, bb]);
        let before = [gain(ba), gain(bb), gain(bc)];
        let depth = core.undo_depth();
        let x = fader_x(&app, ba);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        let after = [gain(ba), gain(bb), gain(bc)];
        assert!(
            after[0] != before[0],
            "the drag must actually move the primary"
        );
        assert!(
            ((after[1] - before[1]) - (after[0] - before[0])).abs() < 0.0001,
            "relinked B partner follows: {:?} -> {:?}",
            before,
            after
        );
        assert_eq!(after[2], before[2], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!([gain(ba), gain(bb), gain(bc)], before);
    }

    #[test]
    fn deleted_linked_partner_is_ignored_at_capture() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().unwrap();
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
        let mut added = Vec::new();
        for volume in [0.5, 0.8, 0.3] {
            let id = core.add_audio_track();
            assert_ne!(id, 0);
            assert!(core.set_volume(id, volume));
            added.push(id);
        }
        app.refresh_arrange_state(&core);
        let tracks_snapshot = app.tracks.get();
        let columns = mixer_columns(&tracks_snapshot);
        let ids: Vec<u32> = added
            .iter()
            .map(|id| {
                columns
                    .iter()
                    .find(|(_, track)| *id == track.id)
                    .map(|(_, track)| track.id)
                    .expect("added track is a mixer column")
            })
            .collect();
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        for id in [a, b] {
            let (x, y) = link_chip(&app, id);
            assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, y)));
        }
        assert_eq!(app.mixer_linked_tracks.get(), vec![a, b]);

        // Delete the linked partner mid-session (the UI delete path
        // prunes selection but not the link set): the next press on
        // A must ignore the dead id and move A alone.
        assert!(core.remove_track(b));
        app.refresh_arrange_state(&core);
        assert!(app.tracks.get().iter().all(|track| track.id != b));
        let before = [gain(a), gain(c)];
        let depth = core.undo_depth();
        let x = fader_x(&app, a);
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Down, x, 300.0)));
        assert!(app.on_mixer_pointer(pointer(CanvasPointerPhase::Up, x, 380.0)));
        assert_ne!(gain(a), before[0], "the pressed strip itself moves");
        assert_eq!(gain(c), before[1], "unlinked C must be untouched");
        assert_eq!(core.undo_depth(), depth + 1);
        core.undo();
        assert_eq!(gain(a), before[0]);
    }
