
    use super::*;

    #[test]
    fn recording_input_labels_prefer_device_channel_names() {
        let names = vec!["Mic 1".to_owned(), "Mic 2".to_owned(), "Line 3".to_owned()];
        assert_eq!(recording_input_label(&[0], &names), "Mic 1");
        assert_eq!(recording_input_label(&[0, 1], &names), "Mic 1–Mic 2");
        assert_eq!(recording_input_label(&[2], &names), "Line 3");
        // Unnamed channels fall back to the numbered form.
        assert_eq!(recording_input_label(&[3], &names), "In 4");
        assert_eq!(recording_input_label(&[1, 3], &names), "Mic 2–In 4");
        assert_eq!(recording_input_label(&[0, 1, 2], &names), "3-channel input");
        assert_eq!(recording_input_label(&[0], &[]), "In 1");
    }

    #[test]
    fn pdc_readout_sanitizes_engine_values() {
        assert_eq!(pdc_readout(2.34, 4.68), "LAT 2.3ms · COMP +4.7ms");
        assert_eq!(pdc_readout(0.0, 0.0), "LAT 0.0ms · COMP +0.0ms");
        assert_eq!(pdc_readout(-1.0, f32::NAN), "LAT 0.0ms · COMP +0.0ms");
        assert_eq!(pdc_readout(f32::INFINITY, -3.0), "LAT 0.0ms · COMP +0.0ms");
    }

    #[test]
    fn fade_shape_cycler_names_and_order() {
        assert_eq!(fade_shape_name(0), "LINEAR");
        assert_eq!(fade_shape_name(1), "S-CURVE");
        assert_eq!(fade_shape_name(2), "EXPONENTIAL");
        assert_eq!(fade_shape_name(3), "EQUAL POWER");
        // Unknown codes display (and cycle from) Linear, like the core.
        assert_eq!(fade_shape_name(4), "LINEAR");
        assert_eq!(fade_shape_name(u8::MAX), "LINEAR");
        assert_eq!(next_fade_shape(0), 1);
        assert_eq!(next_fade_shape(1), 2);
        assert_eq!(next_fade_shape(2), 3);
        assert_eq!(next_fade_shape(3), 0);
        assert_eq!(next_fade_shape(4), 0);
        assert_eq!(next_fade_shape(u8::MAX), 0);
    }

    #[test]
    fn track_rename_helper_rejects_empty_and_commits_valid_names() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.refresh_arrange_state(&core);
        let mirror_name = |app: &HirariAmeApp| {
            app.tracks
                .get()
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.clone())
                .expect("seeded track in mirror")
        };
        let original = mirror_name(&app);

        // Whitespace-only: rejected with feedback, name unchanged in
        // both the mirror and the engine layout.
        assert!(!commit_track_rename(
            &app.core,
            &app.tracks,
            &app.transport_feedback,
            track,
            "   ",
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Track name rejected: name is empty")
        );
        assert_eq!(mirror_name(&app), original);
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.name.as_str()),
            Some(original.as_str())
        );

        // Valid name: commits through the diagnostic twin and the
        // mirror refreshes to the new name.
        assert!(commit_track_rename(
            &app.core,
            &app.tracks,
            &app.transport_feedback,
            track,
            "Renamed Lead",
        ));
        assert_eq!(mirror_name(&app), "Renamed Lead");
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("TRACK RENAMED: Renamed Lead")
        );
    }

    #[test]
    fn track_name_field_paints_in_header_and_enter_submits() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Original"));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        assert!(
            harness
                .find_text_field("track name (Enter to apply)")
                .is_some(),
            "track name field must paint in the inspector header"
        );
        assert!(harness
            .type_text_in_field("track name (Enter to apply)", "X")
            .unwrap());
        harness.press_enter().unwrap();
        let renamed = harness
            .app()
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.name.clone())
            .expect("track still in mirror");
        assert_ne!(renamed, "Original");
        assert!(
            renamed.contains('X'),
            "typed text reached the field: {renamed}"
        );
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some(format!("TRACK RENAMED: {renamed}").as_str())
        );
    }

    #[test]
    fn inspector_monitor_mode_reads_the_engine_not_the_session_tuple() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert!(core.set_track_input_monitor_mode_channels(first, 2, 0, 1));
        assert!(core.set_track_input_monitor_mode_channels(second, 1, 0, 1));

        // A stale session tuple claiming Auto for `first` must not win:
        // switching to `second` shows its stored In, switching back
        // shows `first`'s stored Off — neither resets to Auto.
        let stale = (first, 0);
        assert_eq!(inspector_monitor_mode(app.core.as_deref(), stale, first), 2);
        assert_eq!(
            inspector_monitor_mode(app.core.as_deref(), stale, second),
            1
        );
        // Without a core the tuple is the only store left to show.
        assert_eq!(inspector_monitor_mode(None, (first, 2), first), 2);
        assert_eq!(inspector_monitor_mode(None, (first, 2), second), 0);
    }

    #[test]
    fn monitor_buttons_write_real_engine_modes_across_track_switches() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.piano_track.set(first);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 2000,
            },
        )
        .unwrap();

        macro_rules! click_mode {
            ($track:expr, $mode:expr) => {{
                let action = format!("inspector.monitor.{}.{}", $track, $mode);
                let button = harness
                    .find_button_by_action(&action)
                    .unwrap_or_else(|| panic!("monitor button {action} must paint"));
                let _ = harness.click_button(button);
            }};
        }

        // Off writes mode 2 into the engine (and the session mirror).
        click_mode!(first, 2);
        assert_eq!(core.track_input_monitor_mode(first), Some(2));
        assert_eq!(harness.app().monitor_mode.get(), (first, 2));

        // Switching tracks writes the other track's own mode button and
        // leaves the first track's stored mode untouched.
        harness.app().piano_track.set(second);
        let _ = harness.refresh();
        click_mode!(second, 2);
        assert_eq!(core.track_input_monitor_mode(second), Some(2));
        assert_eq!(core.track_input_monitor_mode(first), Some(2));

        // Back on the first track, Auto writes mode 0 — a real engine
        // write, distinguishable from the old display-only reset.
        harness.app().piano_track.set(first);
        let _ = harness.refresh();
        click_mode!(first, 0);
        assert_eq!(core.track_input_monitor_mode(first), Some(0));
        assert_eq!(core.track_input_monitor_mode(second), Some(2));
        assert_eq!(harness.app().monitor_mode.get(), (first, 0));
    }

    #[test]
    fn deactivate_toggle_writes_the_engine_flag_and_flips_its_label() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let first = core.add_audio_track();
        let second = core.add_audio_track();
        assert_ne!(first, 0);
        assert_ne!(second, 0);
        app.piano_track.set(first);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 2000,
            },
        )
        .unwrap();

        // Upstream `texts()` (#132) replaces the local tree walk.
        let paint_texts = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| harness.texts();
        let click_deactivate = |harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                track: u32| {
            let action = format!("inspector.deactivate.{track}");
            let button = harness
                .find_button_by_action(&action)
                .unwrap_or_else(|| panic!("deactivate button {action} must paint"));
            let _ = harness.click_button(button);
        };

        // Fresh track: active, ghost tone, the label offers deactivation.
        let action = format!("inspector.deactivate.{first}");
        let (tone, disabled) =
            button_state(&harness, &action).expect("deactivate toggle must paint beside Freeze");
        assert_eq!(tone, "Ghost", "an active track is not checked");
        assert!(!disabled, "the toggle is enabled with a core attached");
        assert!(
            paint_texts(&harness)
                .iter()
                .any(|text| text == "Deactivate track"),
            "an active track's toggle must offer deactivation"
        );
        assert_eq!(core.track_deactivated(first), Some(false));

        // Press: the checked diagnostic writes the real engine flag.
        click_deactivate(&mut harness, first);
        assert_eq!(core.track_deactivated(first), Some(true));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("TRACK DEACTIVATED")
        );
        let _ = harness.refresh();
        let (tone, _) = button_state(&harness, &action).expect("toggle must repaint");
        assert_eq!(tone, "Primary", "a deactivated track is checked");
        let texts = paint_texts(&harness);
        assert!(
            texts.iter().any(|text| text == "Activate track"),
            "a deactivated track's toggle must offer activation"
        );
        assert!(
            !texts.iter().any(|text| text == "Deactivate track"),
            "the label must reflect the checked state, not the action just taken"
        );

        // Press again: reactivation restores the engine flag.
        click_deactivate(&mut harness, first);
        assert_eq!(core.track_deactivated(first), Some(false));
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("TRACK ACTIVATED")
        );

        // Per-track state: the second track was never touched, and its
        // own toggle reads active when selected.
        assert_eq!(core.track_deactivated(second), Some(false));
        harness.app().piano_track.set(second);
        let _ = harness.refresh();
        let second_action = format!("inspector.deactivate.{second}");
        let (tone, _) = button_state(&harness, &second_action).expect("second toggle must paint");
        assert_eq!(tone, "Ghost", "the second track stayed active");
    }

    #[test]
    fn previews_track_inspector_input_selector() {
        let Ok(output) = std::env::var("HIRARI_INPUT_NAMES_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let latency = core.get_track_latency_ms(track);
        let compensation = core.get_track_pdc_compensation_ms(track);
        assert!(latency.is_finite() && latency >= 0.0, "latency: {latency}");
        assert!(
            compensation.is_finite() && compensation >= 0.0,
            "compensation: {compensation}"
        );
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 984,
            },
        )
        .unwrap();
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    fn button_state(
        harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
        action_id: &str,
    ) -> Option<(String, bool)> {
        fn walk(
            node: &ame_ui::view::ViewNode,
            action_id: &str,
            found: &mut Option<(String, bool)>,
        ) {
            if let ame_ui::view::ViewKind::Button {
                action_id: Some(id),
                tone,
                disabled,
                ..
            } = &node.kind
            {
                if id == action_id {
                    *found = Some((format!("{tone:?}"), *disabled));
                }
            }
            for child in &node.children {
                walk(child, action_id, found);
            }
        }
        let mut found = None;
        walk(&harness.tree().root, action_id, &mut found);
        found
    }

    #[test]
    fn output_field_label_names_first_direct_edge_or_implicit_main() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let source = core.add_audio_track();
        let bus = core.add_bus_track();
        let bus_b = core.add_bus_track();
        assert_ne!(source, 0);
        assert_ne!(bus, 0);
        assert_ne!(bus_b, 0);
        app.piano_track.set(source);
        app.refresh_arrange_state(&core);
        let mirror = app.tracks.get();
        let name_of = |mirror: &[crate::ui_shared::arrange_model::ArrangeTrack], id: u32| {
            mirror
                .iter()
                .find(|track| track.id == id)
                .map(|track| track.name.clone())
                .expect("track must be mirrored")
        };
        let (bus_name, bus_b_name) = (name_of(&mirror, bus), name_of(&mirror, bus_b));
        let routes_of = |core: &HirariCore| -> Vec<serde_json::Value> {
            serde_json::from_str::<serde_json::Value>(&core.audio_routes_json())
                .ok()
                .and_then(|routes| routes.as_array().cloned())
                .unwrap_or_default()
        };

        // No explicit edge yet: the implicit Main leg carries the track.
        assert_eq!(
            output_field_label(&routes_of(&core), &mirror, source),
            "Main",
            "no direct edge must read as the implicit Main output"
        );
        // A send edge is not the direct output and must not rename it.
        let send_only = vec![serde_json::json!({
            "send": true, "source_id": source, "destination_id": bus,
        })];
        assert_eq!(output_field_label(&send_only, &mirror, source), "Main");
        // The first live direct edge names the field; later edges wait
        // for the Direct chips below.
        let multi = vec![
            serde_json::json!({"send": false, "source_id": source, "destination_id": bus_b}),
            serde_json::json!({"send": false, "source_id": source, "destination_id": bus}),
        ];
        assert_eq!(output_field_label(&multi, &mirror, source), bus_b_name);
        // Seeded through the real engine the chips toggle: the field
        // follows the live snapshot, not a static "Main".
        assert!(core.set_route(source, bus, true));
        app.refresh_arrange_state(&core);
        let mirror = app.tracks.get();
        assert_eq!(
            output_field_label(&routes_of(&core), &mirror, source),
            bus_name,
            "seeded direct edge must name its destination bus"
        );
    }

    #[test]
    fn inspector_tabs_follow_clip_selection_honestly() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();

        // No clip selected: Track is the highlighted tab; Clip stays
        // enabled (the sibling segmented-control idiom) and explains
        // itself through transport feedback instead of being dead.
        assert_eq!(harness.app().selected_clip.get(), None);
        let (tone, disabled) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must paint in the track inspector");
        assert_eq!(
            tone, "Primary",
            "Track tab highlights with no clip selected"
        );
        assert!(!disabled);
        let (tone, disabled) = button_state(&harness, "inspector.tab.clip")
            .expect("Clip tab must paint in the track inspector");
        assert_eq!(
            tone, "Ghost",
            "Clip tab must not highlight with no clip selected"
        );
        assert!(
            !disabled,
            "Clip tab gives feedback when pressed with no clip, so it is not disabled-dead"
        );
        let clip_tab = harness
            .find_button_by_action("inspector.tab.clip")
            .expect("Clip tab must paint in the track inspector");
        let _ = harness.click_button(clip_tab);
        let _ = harness.refresh();
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("Select a clip to edit its fades and gain"),
            "pressing Clip with no selection must explain the prerequisite"
        );

        // A clip is selected (a selection the clip inspector does not
        // claim, so the tabbed track inspector stays mounted): Clip
        // highlights, Track un-highlights, and pressing Track clears
        // the selection — mirroring the clip inspector's
        // `inspector.track` action — returning highlight to Track.
        harness.app_mut().selected_clip.set(Some((track, 999)));
        let _ = harness.refresh();
        let (tone, disabled) = button_state(&harness, "inspector.tab.clip")
            .expect("Clip tab must paint while a clip is selected");
        assert_eq!(
            tone, "Primary",
            "Clip tab highlights when a clip is selected"
        );
        assert!(!disabled);
        let (tone, _) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must paint while a clip is selected");
        assert_eq!(tone, "Ghost");
        let track_tab = harness
            .find_button_by_action("inspector.tab.track")
            .expect("Track tab must paint while a clip is selected");
        let _ = harness.click_button(track_tab);
        let _ = harness.refresh();
        assert_eq!(
            harness.app().selected_clip.get(),
            None,
            "Track tab must clear the clip selection like inspector.track"
        );
        let (tone, _) = button_state(&harness, "inspector.tab.track")
            .expect("Track tab must repaint after clearing");
        assert_eq!(tone, "Primary");
    }

    #[test]
    fn clip_body_paints_when_audio_clip_selected() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-clip-inspector-body-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let frames: u32 = 48_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            bytes.extend(((frame % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        // The host swaps the tabbed track inspector for the clip body
        // while an audio clip is selected: its fade/gain fields paint
        // and its Track return button (inspector.track) is present.
        assert!(
            harness.find_button_by_action("inspector.track").is_some(),
            "clip inspector must paint its Track return button for a selected audio clip"
        );
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "Fade In"),
            "clip body must show clip fields for a selected audio clip: {texts:?}"
        );
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn clip_scalar_sliders_disable_on_a_locked_clip() {
        fn slider_disabled(tree: &ame_ui::view::ViewTree, action: &str) -> Option<bool> {
            let mut nodes = vec![&tree.root];
            while let Some(node) = nodes.pop() {
                if let ame_ui::view::ViewKind::Slider {
                    action_id,
                    disabled,
                    ..
                } = &node.kind
                {
                    if action_id.as_deref() == Some(action) {
                        return Some(*disabled);
                    }
                }
                nodes.extend(&node.children);
            }
            None
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let wav = std::env::temp_dir().join(format!(
            "hirari-clip-inspector-locked-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let frames: u32 = 48_000;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + frames * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((frames * 2).to_le_bytes());
        for frame in 0..frames {
            bytes.extend(((frame % 64) as i16 * 256).to_le_bytes());
        }
        std::fs::write(&wav, &bytes).unwrap();
        assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
        app.piano_track.set(track);
        app.show_genesis.set(false);
        app.workspace_screen.set("ARRANGE".to_owned());
        for _ in 0..12 {
            app.poll_engine();
        }
        let clip_id = {
            let tracks = app.tracks.get();
            tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.first())
                .map(|clip| clip.id)
                .expect("audio clip must exist")
        };
        assert!(clip_id > 0);
        app.selected_clip.set(Some((track, clip_id)));
        let actions = [
            format!("clip.fade_in.{clip_id}"),
            format!("clip.fade_out.{clip_id}"),
            format!("clip.gain.{clip_id}"),
        ];
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(false),
                "unlocked clip's {action} slider must paint enabled"
            );
        }

        // Lock the clip: the core scalar policy refuses every scalar
        // edit, and the inspector's fade/gain sliders must disable on
        // the same gate the fade-shape buttons already used instead of
        // engaging a drag that silently aborts.
        assert!(core.set_region_locked(track, clip_id as u32, true));
        assert!(!core.set_region_fades(track, clip_id as u32, 0.5, 0.0));
        assert!(!core.set_region_gain(track, clip_id as u32, 1.5));
        assert!(!core.set_region_fade_shapes(track, clip_id as u32, 1, 0));
        harness.app_mut().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(true),
                "locked clip's {action} slider must paint disabled"
            );
        }

        // Unlocking re-enables the same sliders.
        assert!(core.set_region_locked(track, clip_id as u32, false));
        harness.app_mut().refresh_arrange_state(&core);
        harness.refresh().unwrap();
        for action in &actions {
            assert_eq!(
                slider_disabled(harness.tree(), action),
                Some(false),
                "unlocked clip's {action} slider must paint enabled again"
            );
        }
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn notation_panel_labels_itself_editable() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("MIDI".to_owned());
        app.show_notation.set(true);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 1400,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text == "MIDI NOTATION"),
            "notation panel title must paint: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "EDITABLE"),
            "notation panel must label itself EDITABLE beside its title: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text == "READ-ONLY"),
            "editable notation must not keep the stale READ-ONLY label: {texts:?}"
        );
    }
