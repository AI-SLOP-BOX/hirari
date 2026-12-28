

    #[test]
    fn split_button_skips_other_track_selection_and_retains_it_on_refusal() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track_a = core.add_midi_track();
                let track_b = core.add_midi_track();
                assert_ne!(track_a, 0);
                assert_ne!(track_b, 0);
                assert_ne!(track_a, track_b);
                // One 2-beat note per track, both spanning beat 1.
                for (track, pitch) in [(track_a, 60u8), (track_b, 62)] {
                    let start = core.beats_to_samples(0.0);
                    core.set_midi_note(track, pitch, 90, start, core.beats_to_samples(2.0) - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                // The roll edits track B; track A's note is a ghost.
                app.piano_track.set(track_b);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let split_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.split_selection")
                        .expect("split button must paint")
                };
                let index_of = |app: &HirariAmeApp, track: u32, pitch: u8| {
                    app.piano_notes
                        .get()
                        .iter()
                        .position(|note| note.track_id == track && note.pitch == pitch)
                        .expect("seeded note must mirror into the roll")
                };
                let shapes_on = |app: &HirariAmeApp, track: u32| {
                    let mut shapes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| {
                            (
                                note.pitch,
                                (note.start_beat * 100.0).round() / 100.0,
                                (note.length_beats * 100.0).round() / 100.0,
                            )
                        })
                        .collect();
                    shapes.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    shapes
                };
                let a_index = index_of(harness.app(), track_a, 60);
                let b_index = index_of(harness.app(), track_b, 62);

                // Only the other track's note selected: the cut
                // refuses honestly (not "playhead outside"), retains
                // the selection, and mints no undo entry.
                harness.app().selected_note.set(Some(a_index));
                harness.app().selected_notes.set(Vec::new());
                harness.app().playhead_beats.set(1.0);
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No selected note on this track; 1 selected on other tracks skipped")
                );
                assert_eq!(harness.app().selected_note.get(), Some(a_index));
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                assert_eq!(shapes_on(harness.app(), track_b), vec![(62, 0.0, 2.0)]);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Cross-track selection: the track-B primary splits,
                // the track-A extra is reported skipped and retained
                // at its republished index.
                harness.app().selected_note.set(Some(b_index));
                harness.app().selected_notes.set(vec![a_index]);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 1.00 BEATS: 1 NOTES; 1 SELECTED ON OTHER TRACKS SKIPPED"
                );
                assert_eq!(
                    shapes_on(harness.app(), track_b),
                    vec![(62, 0.0, 1.0), (62, 1.0, 1.0)]
                );
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                let a_retained = index_of(harness.app(), track_a, 60);
                assert_eq!(harness.app().selected_note.get(), None);
                assert_eq!(harness.app().selected_notes.get(), vec![a_retained]);
                harness.refresh().unwrap();

                // Forced engine refusal: a NUL in the lyric passes
                // UI-side clamping but fails core contract
                // validation (the `replace_notes` refusal precedent
                // in mod.rs), so the split replace is refused.
                let mut poisoned = harness.app().piano_notes.get();
                let poison_index = poisoned
                    .iter()
                    .position(|note| {
                        note.track_id == track_b && note.pitch == 62 && note.start_beat == 0.0
                    })
                    .expect("first split half must mirror into the roll");
                poisoned[poison_index].lyric = "bad\0lyric".to_owned();
                harness.app().piano_notes.set(poisoned);
                let b_first = index_of(harness.app(), track_b, 62);
                harness.app().selected_note.set(Some(b_first));
                harness.app().selected_notes.set(vec![a_retained]);
                harness.app().playhead_beats.set(0.5);
                let status_before = harness.app().status.get();
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                // Feedback surfaces the refusal (no success status),
                // the whole selection is retained, and the engine
                // notes republish unchanged with no undo entry.
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Split note FAILED; 1 selected on other tracks skipped")
                );
                assert_eq!(harness.app().status.get(), status_before);
                assert_eq!(harness.app().selected_note.get(), Some(b_first));
                assert_eq!(harness.app().selected_notes.get(), vec![a_retained]);
                assert_eq!(index_of(harness.app(), track_b, 62), b_first);
                assert_eq!(index_of(harness.app(), track_a, 60), a_retained);
                assert_eq!(
                    shapes_on(harness.app(), track_b),
                    vec![(62, 0.0, 1.0), (62, 1.0, 1.0)]
                );
                assert_eq!(shapes_on(harness.app(), track_a), vec![(60, 0.0, 2.0)]);
                assert_eq!(core.undo_top_name(), top_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn previews_split_note_at_playhead() {
        // PNG preview (manual): HIRARI_SPLIT_SHOT=/path/out.png
        // renders the MIDI workspace right after SPLIT cut a selected
        // 4-beat note at the beat-2 playhead into two 2-beat notes.
        let Ok(output) = std::env::var("HIRARI_SPLIT_SHOT") else {
            return;
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 100, start, core.beats_to_samples(4.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let first = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("seeded note must mirror into the roll");
                app.selected_note.set(Some(first));
                app.playhead_beats.set(2.0);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1200,
                    },
                )
                .unwrap();
                let split = harness
                    .find_button_by_action("piano.split_selection")
                    .expect("split button must paint");
                assert!(harness.click_button(split).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 2.00 BEATS: 1 NOTES"
                );
                harness.refresh().unwrap();
                // Frame the shot on the first two bars so the two
                // halves read at a glance instead of the default
                // whole-timeline fit shrinking them to a sliver.
                harness.app().timeline_end_beats.set(8.0);
                harness
                    .render_frame_png(std::path::Path::new(&output))
                    .unwrap();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn convert_note_expression_button_converts_controller_lanes_and_reports() {
        use crate::ameui::shell::draw_piano::{set_piano_controller_lane, PianoControllerLane};
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                let length = core.beats_to_samples(2.0) - start;
                core.set_midi_note(track, 60, 100, start, length);
                assert!(core.set_clip_controller_events(
                    track,
                    0,
                    ClipControllerKind::Cc { number: 74 },
                    vec![ClipControllerEventContract {
                        track_id: track,
                        region_id: 0,
                        kind: ClipControllerKind::Cc { number: 74 },
                        sample: start + length / 2,
                        value: 127,
                    }],
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                set_piano_controller_lane(PianoControllerLane::Velocity);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let convert = harness
                    .find_button_by_action("piano.convert_note_expression")
                    .expect("convert button must paint");
                assert!(harness.click_button(convert).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE EXPRESSION: 1 POINTS ON 1 NOTES (0 LEFT)"
                );
                let curves: serde_json::Value =
                    serde_json::from_str(&core.midi_note_expression_json(track, start, 60))
                        .expect("expression JSON must parse");
                let curves = curves.as_array().expect("curves array");
                assert_eq!(curves.len(), 1);
                assert_eq!(curves[0]["parameter"], serde_json::json!("controller:74"));
                assert_eq!(curves[0]["points"][0]["offset_samples"], length / 2);
                assert_eq!(curves[0]["points"][0]["value"].as_f64(), Some(1.0));

                // One undo step takes the conversion back.
                core.undo();
                assert_eq!(core.midi_note_expression_json(track, start, 60), "[]");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn snap_to_scale_button_moves_selected_notes_and_undoes_in_one_step() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                assert!(core.set_tonal_scale(0, 0));
                for (pitch, beat) in [(61u8, 0.0f64), (66, 1.0), (63, 2.0)] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.5);
                    core.set_midi_note(track, pitch, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                let pitches = |app: &HirariAmeApp| -> Vec<(u8, f32)> {
                    let mut pitches: Vec<(u8, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat))
                        .collect();
                    pitches.sort_by(|a, b| a.1.total_cmp(&b.1));
                    pitches
                };
                assert_eq!(
                    pitches(harness.app()),
                    vec![(61, 0.0), (66, 1.0), (63, 2.0)]
                );
                let button = harness
                    .find_button_by_action("piano.snap_to_scale")
                    .expect("snap to scale button must paint");

                // No selection: reports and changes nothing.
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: NO SELECTION");
                harness.refresh().unwrap();

                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_note.set(Some(indexes[0]));
                harness
                    .app()
                    .selected_notes
                    .set(vec![indexes[1], indexes[2]]);
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: 3 NOTES");
                assert_eq!(
                    pitches(harness.app()),
                    vec![(60, 0.0), (65, 1.0), (62, 2.0)]
                );
                harness.refresh().unwrap();

                // Already in scale: the second press reports all in scale.
                assert!(harness.click_button(button).unwrap());
                assert_eq!(harness.app().status.get(), "SCALE SNAP: ALL IN SCALE");
                harness.refresh().unwrap();

                // One engine undo restores all three pitches.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    pitches(harness.app()),
                    vec![(61, 0.0), (66, 1.0), (63, 2.0)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
