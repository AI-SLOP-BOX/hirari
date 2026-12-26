

    #[test]
    fn context_menu_duplicates_the_clicked_clip() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-ctx-dup-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 330.0, 4_800);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let clip_id = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .expect("seeded region publishes a clip");
        invoke(&mut app, &format!("ctx.clip.duplicate.{track}.{clip_id}"));
        let clips = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(clips, 2, "context Duplicate clip adds one region");
        let selected = app.selected_clip.get().expect("duplicate selects its copy");
        invoke(&mut app, "ctx.clip.copy.placeholder");
        assert!(app.arrange_clip_clipboard.get().is_none());
        invoke(
            &mut app,
            &format!("ctx.clip.copy.{}.{}", selected.0, selected.1),
        );
        assert!(
            app.arrange_clip_clipboard.get().is_some(),
            "context Copy clip fills the clip clipboard"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.cut.{}.{}", selected.0, selected.1),
        );
        let clips = app.tracks.with(|tracks| {
            tracks
                .iter()
                .find(|t| t.id == track)
                .map_or(0, |t| t.clips.len())
        });
        assert_eq!(clips, 1, "context Cut clip removes the cut clip");
        let remaining = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| clip.id)
            })
            .unwrap();
        invoke(&mut app, &format!("ctx.clip.mute.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.muted)),
            "context Mute clip mutes the clip"
        );
        assert_eq!(app.status.get(), "CLIP MUTED");
        app.selected_clip.set(Some((track, remaining)));
        assert!(press(
            &mut app,
            "m",
            KeyModifiers {
                control: true,
                shift: true,
                ..Default::default()
            }
        ));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.muted)),
            "Ctrl+Shift+M unmutes the selected clip"
        );
        invoke(&mut app, "arrange.mute_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.muted)),
            "Arrange menu mutes the selected clip"
        );
        invoke(&mut app, &format!("ctx.clip.reverse.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.reverse)),
            "context Reverse clip reverses the clip"
        );
        assert_eq!(app.status.get(), "CLIP REVERSED");
        invoke(&mut app, &format!("ctx.clip.lock.{track}.{remaining}"));
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.locked)),
            "context Lock clip locks the clip"
        );
        assert_eq!(app.status.get(), "CLIP LOCKED");
        app.transport_feedback.set(None);
        invoke(&mut app, "arrange.reverse_selected_clip");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Selected clip is locked"),
            "a locked clip refuses reverse"
        );
        invoke(&mut app, "arrange.lock_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.locked)),
            "Arrange menu unlocks the selected clip"
        );
        invoke(&mut app, "arrange.reverse_selected_clip");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| !clip.reverse)),
            "Arrange menu unreverses the selected clip"
        );
        assert_eq!(app.status.get(), "CLIP UNREVERSED");
        assert!(core.set_region_gain(track, remaining as u32, 0.5));
        assert!(core.set_region_fades(track, remaining as u32, 0.2, 0.3));
        assert!(core.set_region_loop_count(track, remaining as u32, 2));
        app.refresh_arrange_state(&core);
        app.selected_clip.set(Some((track, remaining)));
        invoke(
            &mut app,
            &format!("ctx.clip.gain_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP GAIN RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| (clip.gain - 1.0).abs() < 1.0e-5)),
            "context Reset clip gain restores unity gain"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.fades_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP FADES RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_in.abs() < 1.0e-5 && clip.fade_out.abs() < 1.0e-5)),
            "context Reset clip fades clears both fades"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.loop_cycle.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP LOOP 4×");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.loop_count == 4)),
            "context Cycle clip loop advances 2 -> 4"
        );
        invoke(&mut app, "arrange.cycle_clip_loop");
        assert_eq!(app.status.get(), "CLIP LOOP 1×");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.loop_count == 1)),
            "Arrange menu Cycle Clip Loop wraps 4 -> 1"
        );
        invoke(
            &mut app,
            &format!("ctx.clip.fade_in_shape.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "FADE IN SHAPE S-CURVE");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_in_shape == 1)),
            "context Cycle fade in shape advances the in-edge shape"
        );
        invoke(&mut app, "arrange.cycle_clip_fade_out_shape");
        assert_eq!(app.status.get(), "FADE OUT SHAPE S-CURVE");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| clip.fade_out_shape == 1)),
            "Arrange menu Cycle Clip Fade Out Shape advances the out-edge shape"
        );
        invoke(&mut app, &format!("ctx.clip.pitch_up.{track}.{remaining}"));
        assert_eq!(app.status.get(), "CLIP PITCH +1.0 st");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(|clip| (clip.pitch_semitones - 1.0).abs() < 1.0e-4)),
            "context Raise clip pitch +1 shifts pitch"
        );
        invoke(&mut app, "arrange.clip_pitch_down");
        assert_eq!(app.status.get(), "CLIP PITCH +0.0 st");
        assert!(core.set_region_trim(track, remaining as u32, 0.25, 0.75));
        app.refresh_arrange_state(&core);
        app.selected_clip.set(Some((track, remaining)));
        invoke(
            &mut app,
            &format!("ctx.clip.trim_reset.{track}.{remaining}"),
        );
        assert_eq!(app.status.get(), "CLIP TRIM RESET");
        assert!(
            app.tracks.with(|tracks| tracks
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| t.clips.first())
                .is_some_and(
                    |clip| clip.trim_start.abs() < 1.0e-5 && (clip.trim_end - 1.0).abs() < 1.0e-5
                )),
            "context Reset clip trim restores the full source window"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn modal_entrance_fade_starts_partial_and_settles() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.about_open.set(true);
        let _ = app.describe();
        assert_eq!(
            app.modal_fade.get(),
            0.2,
            "a freshly opened modal starts partially faded in"
        );
        for _ in 0..4 {
            let _ = app.describe();
        }
        assert_eq!(app.modal_fade.get(), 1.0, "the modal reaches full opacity");
        app.about_open.set(false);
        let _ = app.describe();
        assert_eq!(app.modal_fade.get(), 1.0);
    }

    #[test]
    fn clip_drag_preview_reports_live_status() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-drag-status-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        app.arrange_snap_division.set(16.0);
        let (clip_id, clip_start) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat))
            })
            .expect("seeded region publishes a clip");
        let down_x = f64::from(geometry.header_width)
            + f64::from(clip_start) * f64::from(geometry.px_per_beat);
        let down_y = f64::from(geometry.ruler_height + geometry.lane_height * 0.5);
        app.move_clip = Some((track, clip_id));
        app.move_start_beat = clip_start;
        app.down_x = down_x;
        app.down_y = down_y;
        app.move_delta_beats = 0.0;
        app.move_destination = Some(track);
        let event = CanvasPointerEvent {
            phase: CanvasPointerPhase::Moved,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x: down_x + 2.0 * f64::from(geometry.px_per_beat),
            y: down_y,
            button: Some(ame_ui::event::PointerButton::Primary),
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        app.update_clip_move_preview(&event);
        assert!(
            app.status.get().starts_with("MOVE "),
            "dragging a clip reports its live target: {}",
            app.status.get()
        );
        let expected = format!("@ {:.2} BEATS", clip_start + 2.0);
        assert!(
            app.status.get().contains(&expected),
            "the snapped target beat is shown ({expected}): {}",
            app.status.get()
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_tracks_clips_and_headers() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-hover-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let lane_count = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lane_count, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let (clip_id, start) = app
            .tracks
            .with(|tracks| {
                tracks
                    .iter()
                    .find(|t| t.id == track)
                    .and_then(|t| t.clips.first())
                    .map(|clip| (clip.id, clip.start_beat))
            })
            .expect("seeded region publishes a clip");
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let y = f64::from(geometry.ruler_height + geometry.lane_height * 0.5);
        let clip_x = f64::from(geometry.header_width)
            + f64::from(start) * f64::from(geometry.px_per_beat)
            + 10.0;
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Moved, clip_x, y))
        );
        assert_eq!(app.arrange_hover_clip.get(), (track, clip_id));
        assert_eq!(app.arrange_hover_track.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(geometry.header_width * 0.5),
                y
            )
        ));
        assert_eq!(app.arrange_hover_track.get(), track);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_track.get(), 0);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_highlights_marker_chip_in_ruler() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.timeline_end_beats.set(64.0);
        app.markers
            .set(vec![crate::ui_shared::arrange_model::ArrangeMarker {
                id: 77,
                label: "Verse".to_owned(),
                beat: 4.0,
                color: [166, 111, 245],
                end_beat: Some(8.0),
            }]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 64.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let x_for_beat = |beat: f32| f64::from(geometry.header_width + beat * geometry.px_per_beat);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(5.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert_eq!(app.arrange_hover_clip.get(), (0, 0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(10.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(geometry.header_width * 0.5),
                6.0
            )
        ));
        assert_eq!(app.arrange_hover_marker.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), 6.0)
        ));
        assert_eq!(app.arrange_hover_marker.get(), 77);
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_marker.get(), 0);
    }

    #[test]
    fn arrange_hover_highlights_automation_point() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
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
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        let lanes = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lanes, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let lane_top = geometry.ruler_height;
        let inner = (geometry.lane_height - 8.0).max(4.0);
        let point_x = f64::from(geometry.x_for_beat(4.0));
        let point_y = f64::from(lane_top + 4.0 + inner * (1.0 - 1.25 / 2.0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y)
        ));
        assert_eq!(app.arrange_hover_auto.get(), (track, 3));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y + 40.0)
        ));
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
        app.auto_mode.set(false);
        let _ = app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y),
        );
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
        app.arrange_geometry = geometry;
        app.auto_mode.set(true);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, point_x, point_y),
        ));
        assert_eq!(app.arrange_hover_auto.get(), (track, 3));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_auto.get(), (0, 0));
    }

    #[test]
    fn arrange_hover_highlights_clip_fade_and_gain_handles() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let path = std::env::temp_dir().join(format!(
            "hirari-handle-hover-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        write_sine_wav(&path, 440.0, 96_000);
        assert!(core.add_region(track, path.to_str().expect("path"), 4.0));
        app.refresh_arrange_state(&core);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        let lane_count = app.tracks.get().len().max(1);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 32.0, lane_count, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let tracks = app.tracks.get();
        let track_view = tracks
            .iter()
            .find(|candidate| candidate.id == track)
            .expect("seeded track exists");
        let clip = track_view
            .clips
            .first()
            .expect("seeded region publishes a clip")
            .clone();
        let clip_id = clip.id;
        app.selected_clip.set(Some((track, clip_id)));
        app.selected_clips.set(Vec::new());
        app.auto_track.set(track);
        let (lane_top, lane_height) =
            geometry.clip_lane(0, track_view.has_mixed_clips(), clip.midi);
        let (clip_x, clip_y, clip_width, _) = crate::ui_shared::arrange_model::clip_body_rect(
            &geometry,
            lane_top,
            lane_height,
            &clip,
        );
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let gain_y = f64::from(crate::ui_shared::arrange_model::clip_gain_line_y(
            lane_top,
            lane_height,
            clip.gain,
        ));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip_width * 0.5),
                gain_y
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 3));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip.fade_in * clip_width),
                f64::from(clip_y + 2.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 1));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip_width * 0.5),
                f64::from(clip_y + 40.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (0, 0, 0));
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(
                CanvasPointerPhase::Moved,
                f64::from(clip_x + clip.fade_in * clip_width),
                f64::from(clip_y + 2.0)
            )
        ));
        assert_eq!(app.arrange_hover_handle.get(), (track, clip_id, 1));
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_handle.get(), (0, 0, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn arrange_hover_highlights_arranger_section() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.timeline_end_beats.set(64.0);
        app.arranger_sections
            .set(vec![crate::ui_shared::arrange_model::ArrangeSection {
                id: 31,
                name: "Verse".to_owned(),
                start_beat: 4.0,
                end_beat: 12.0,
            }]);
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 64.0, 1, 1.0, 0.0);
        app.arrange_geometry = geometry;
        app.arrange_bounds = (0.0, 0.0, 1100.0, 400.0);
        let event = |phase: CanvasPointerPhase, x: f64, y: f64| CanvasPointerEvent {
            phase,
            kind: ame_ui::app::CanvasPointerKind::Mouse,
            pointer_id: None,
            x,
            y,
            button: None,
            modifiers: KeyModifiers::default(),
            pressure: None,
            tilt: None,
            coalesced_samples: Vec::new(),
            click_count: 1,
            space_pressed: false,
            delta_x: 0.0,
            delta_y: 0.0,
            locked: false,
        };
        let x_for_beat = |beat: f32| f64::from(geometry.header_width + beat * geometry.px_per_beat);
        let band_y = f64::from(geometry.ruler_height - 3.0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(6.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 31);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(20.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 0);
        assert!(app.canvas_pointer_event_impl(
            "arrange",
            event(CanvasPointerPhase::Moved, x_for_beat(8.0), band_y)
        ));
        assert_eq!(app.arrange_hover_section.get(), 31);
        assert!(
            app.canvas_pointer_event_impl("arrange", event(CanvasPointerPhase::Leave, 0.0, 0.0))
        );
        assert_eq!(app.arrange_hover_section.get(), 0);
    }
