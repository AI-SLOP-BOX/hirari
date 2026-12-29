

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_helpers_add_gain_remove_against_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_cues)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_cues() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let cues = app.control_room_cues.clone();
        let active = app.control_room_active_cue.clone();

        assert!(cue_add(&app.core, &cues), "ADD CUE must reach the engine");
        assert_eq!(cues.get().len(), 1);
        let id = cues.get()[0].id;
        assert_ne!(id, 0);
        assert!(
            core.control_room_json().contains(&format!("\"id\":{id}")),
            "engine state must carry the new cue"
        );

        assert!(cue_set_gain(&app.core, &cues, id, 2.5));
        assert_eq!(cues.get()[0].gain, 2.5);
        assert!(cue_set_enabled(&app.core, &cues, id, false));
        assert!(!cues.get()[0].enabled);
        assert!(cue_set_click(&app.core, &cues, id, true));
        assert!(cues.get()[0].click_enabled);

        // Output channel cycles None -> 0 -> 2 -> ... -> 30 -> None.
        assert_eq!(cues.get()[0].output_channel, None);
        assert!(cue_cycle_output_channel(&app.core, &cues, id));
        assert_eq!(cues.get()[0].output_channel, Some(0));
        assert!(cue_cycle_output_channel(&app.core, &cues, id));
        assert_eq!(cues.get()[0].output_channel, Some(2));
        for _ in 0..15 {
            assert!(cue_cycle_output_channel(&app.core, &cues, id));
        }
        assert_eq!(cues.get()[0].output_channel, None);

        assert!(cue_remove(&app.core, &cues, &active, id));
        assert!(cues.get().is_empty());
        assert!(
            !core.control_room_json().contains(&format!("\"id\":{id}")),
            "engine state must drop the removed cue"
        );
    }

    #[test]
    fn talkback_channel_and_test_tone_wire_to_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert_eq!(core.control_room_talkback_input_channel(), 0);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_control_room.set(true);
                app.show_spectrum.set(false);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 806,
                    },
                )
                .unwrap();
                let tb = harness
                    .find_button("CH 0")
                    .expect("talkback channel cycler must paint");
                assert!(harness.click_button(tb).unwrap());
                assert_eq!(core.control_room_talkback_input_channel(), 1);

                let tone = harness
                    .find_button("TEST TONE")
                    .expect("test tone button must paint");
                assert!(harness.click_button(tone).unwrap());
                assert!(core.is_test_tone_enabled());
                assert!(harness.app().test_tone_enabled.get());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn cue_click_checkbox_toggles_through_harness() {
        // Batch 438 (#126): the CLICK checkbox is driven through the
        // real harness press path (click_checkbox resolves the
        // clip-visible center and delivers the toggle), not the
        // helper fn directly.
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let cues = app.control_room_cues.clone();
                assert!(cue_add(&app.core, &cues), "ADD CUE must seed a cue");
                let id = cues.get()[0].id;
                assert!(!cues.get()[0].click_enabled);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_control_room.set(true);
                app.show_spectrum.set(false);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                fn find_checkbox(
                    tree: &ame_ui::view::ViewTree,
                    action_id: &str,
                ) -> Option<ame_ui::view::ViewId> {
                    fn walk(
                        node: &ame_ui::view::ViewNode,
                        action_id: &str,
                    ) -> Option<ame_ui::view::ViewId> {
                        if let ame_ui::view::ViewKind::Checkbox {
                            action_id: node_action,
                            ..
                        } = &node.kind
                        {
                            if node_action.as_deref() == Some(action_id) {
                                return Some(node.id);
                            }
                        }
                        node.children
                            .iter()
                            .find_map(|child| walk(child, action_id))
                    }
                    walk(&tree.root, action_id)
                }
                let action = format!("control_room.cue_click.{id}");
                let checkbox = find_checkbox(&harness.tree(), &action)
                    .expect("cue CLICK checkbox must paint while control room is shown");
                assert!(
                    harness.click_checkbox(checkbox).unwrap(),
                    "harness checkbox click must land"
                );
                assert!(
                    harness.app().control_room_cues.get()[0].click_enabled,
                    "mirror must follow the toggle"
                );
                assert!(
                    core.control_room_json().contains("\"click_enabled\":true"),
                    "engine state must carry click_enabled=true: {}",
                    core.control_room_json()
                );
                let _ = harness.refresh();
                let checkbox = find_checkbox(&harness.tree(), &action)
                    .expect("cue CLICK checkbox must repaint");
                assert!(harness.click_checkbox(checkbox).unwrap());
                assert!(
                    !harness.app().control_room_cues.get()[0].click_enabled,
                    "second click must toggle back off"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn reference_helpers_round_trip_and_refuse_against_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_reference)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_reference() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let feedback = app.transport_feedback.clone();

        // Refused: audition cannot be enabled with no reference track,
        // and a blank track path is rejected. Both leave the engine
        // state untouched and report through the feedback slot.
        assert!(!reference_set_enabled(&app.core, &feedback, true));
        assert_eq!(
            feedback.get().as_deref(),
            Some("Set reference audition FAILED")
        );
        assert_eq!(reference_state(&core), (None, false));
        assert!(!reference_set_track(
            &app.core,
            &feedback,
            Some("  ".to_owned())
        ));
        assert_eq!(
            feedback.get().as_deref(),
            Some("Set reference track FAILED")
        );
        assert_eq!(reference_state(&core), (None, false));

        // Choosing a track stores it and auto-enables the audition.
        assert!(reference_set_track(
            &app.core,
            &feedback,
            Some("Reference Mix".to_owned())
        ));
        assert_eq!(
            reference_state(&core),
            (Some("Reference Mix".to_owned()), true)
        );
        assert!(
            core.control_room_json()
                .contains("\"reference_track\":\"Reference Mix\""),
            "engine state must carry the reference track"
        );

        // The toggle round-trips off and back on, keeping the track.
        assert!(reference_set_enabled(&app.core, &feedback, false));
        assert_eq!(
            reference_state(&core),
            (Some("Reference Mix".to_owned()), false)
        );
        assert!(reference_set_enabled(&app.core, &feedback, true));
        assert_eq!(
            reference_state(&core),
            (Some("Reference Mix".to_owned()), true)
        );

        // Picker options come from the mirrored track list and offer
        // audio lanes only (the aux return is excluded).
        let audio_id = core.add_audio_track();
        assert_ne!(audio_id, 0);
        let aux_id = core.add_aux_track();
        assert_ne!(aux_id, 0);
        app.workspace_screen.set("MASTER".to_owned());
        app.show_control_room.set(true);
        app.show_spectrum.set(false);
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let options = reference_audio_tracks(&app.tracks.get());
        assert!(
            options.iter().any(|(id, _)| *id == audio_id),
            "seeded audio track must be listed as a reference option"
        );
        assert!(
            !options.iter().any(|(id, _)| *id == aux_id),
            "aux return must not be offered as a reference track"
        );
    }

    #[test]
    fn reference_picker_and_toggle_wire_to_engine() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let first_id = core.add_audio_track();
                let second_id = core.add_audio_track();
                assert_ne!(first_id, 0);
                assert_ne!(second_id, 0);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_control_room.set(true);
                app.show_spectrum.set(false);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let names: Vec<String> = reference_audio_tracks(&app.tracks.get())
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect();
                assert_eq!(names.len(), 2, "both seeded audio tracks must mirror");

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                // The picker lists both seeded audio tracks.
                for name in &names {
                    assert!(
                        harness.find_button(name).is_some(),
                        "reference picker must list {name}"
                    );
                }

                // The audition toggle paints (disabled until a track
                // is selected — readback asserted below). Toggle
                // activation is covered through the same
                // `reference_set_enabled` helper the checkbox calls,
                // in `reference_helpers_round_trip_and_refuse_against_engine`;
                // the harness checkbox press path itself is covered by
                // `cue_click_checkbox_toggles_through_harness` above.
                assert!(
                    harness.find_interactive("AUDITION REFERENCE").is_some(),
                    "audition reference toggle must paint"
                );
                assert_eq!(reference_state(&core), (None, false));

                // Picking the first track selects it and enables the
                // audition; the rebuilt picker marks it current.
                let first = harness
                    .find_button(&names[0])
                    .expect("first reference track must paint");
                assert!(harness.click_button(first).unwrap());
                assert_eq!(reference_state(&core), (Some(names[0].clone()), true));
                assert!(
                    harness.find_button(&format!("● {}", names[0])).is_some(),
                    "current reference track must carry the selection marker"
                );

                // The toggle's handler turns the audition off and
                // back on through the engine, keeping the track.
                let core_opt = harness.app().core.clone();
                let feedback = harness.app().transport_feedback.clone();
                assert!(reference_set_enabled(&core_opt, &feedback, false));
                assert_eq!(reference_state(&core), (Some(names[0].clone()), false));
                assert!(reference_set_enabled(&core_opt, &feedback, true));
                assert_eq!(reference_state(&core), (Some(names[0].clone()), true));

                // Picking the other track moves the reference.
                let second = harness
                    .find_button(&names[1])
                    .expect("second reference track must paint");
                assert!(harness.click_button(second).unwrap());
                assert_eq!(reference_state(&core), (Some(names[1].clone()), true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn previews_control_room_speakers_with_engine_gain() {
        let Ok(output) = std::env::var("HIRARI_CONTROL_ROOM_SHOT") else {
            return;
        };
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.add_control_room_speaker("Alt Monitors", 3.0));
        assert!(core.select_control_room_speaker(1));
        assert!(core.upsert_control_room_cue(7, 1.5, true));
        app.workspace_screen.set("MASTER".to_owned());
        app.screen_fade_from.set("MASTER".to_owned());
        app.screen_fade.set(1.0);
        app.show_control_room.set(true);
        app.show_spectrum.set(false);
        app.show_genesis.set(false);
        // Drive the poll so the mirrored speaker state is populated.
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 806,
            },
        )
        .unwrap();
        assert!(
            harness.find_button("● Alt Monitors").is_some(),
            "selected speaker row must paint its name with the selection marker"
        );
        assert!(
            harness.find_button("CUE 7").is_some(),
            "cue row must paint its select label"
        );
        harness
            .render_frame_png(std::path::Path::new(&output))
            .unwrap();
    }

    #[test]
    fn speaker_poll_sync_reflects_engine_speakers_and_gains() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_speakers)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_speakers() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");

        // Engine-side speaker the UI list does not know about yet.
        assert!(core.add_control_room_speaker("Alt Monitors", 2.0));
        assert!(core.select_control_room_speaker(1));

        // The periodic poll mirrors speakers, gains, and selection.
        for _ in 0..12 {
            app.poll_engine();
        }
        assert!(
            app.control_room_speakers
                .get()
                .iter()
                .any(|name| name == "Alt Monitors"),
            "poll must mirror engine speaker names"
        );
        assert_eq!(app.control_room_speaker_index.get(), 1);
        assert_eq!(app.control_room_speaker_gains.get().get(1), Some(&2.0));

        // A later engine-side gain change reaches the mirrored state
        // (and therefore the slider's initial value) on the next sync.
        assert!(core.set_control_room_speaker_gain(1, 3.0));
        for _ in 0..12 {
            app.poll_engine();
        }
        assert_eq!(app.control_room_speaker_gains.get().get(1), Some(&3.0));
    }

    #[test]
    fn monitor_level_slider_scales_control_room_gain() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("MASTER".to_owned());
                app.show_control_room.set(true);
                app.show_spectrum.set(false);
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1000,
                    },
                )
                .unwrap();
                let slider = {
                    let mut nodes = vec![&harness.tree().root];
                    let mut found = None;
                    while let Some(node) = nodes.pop() {
                        if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                            if action_id.as_deref() == Some("control_room.monitor_level") {
                                found = Some(node.id);
                                break;
                            }
                        }
                        nodes.extend(&node.children);
                    }
                    found
                }
                .expect("monitor level slider must paint");
                assert!(harness.drag_slider_to(slider, 0.5).unwrap());
                assert!((core.control_room_monitor_level() - 2.0).abs() < 0.05);
                assert!((core.control_room_monitor_gain() - 2.0).abs() < 0.05);
                assert!(core.control_room_json().contains("\"monitor_level\""));
                assert!(core.set_control_room_dim_db(-20.0));
                core.set_control_room_dim(true);
                assert!((core.control_room_monitor_gain() - 0.2).abs() < 0.05);
                assert!(!core.set_control_room_monitor_level(f32::NAN));
                assert!(!core.set_control_room_monitor_level(-1.0));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
