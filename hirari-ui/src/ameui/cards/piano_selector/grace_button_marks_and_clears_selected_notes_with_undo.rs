

    #[test]
    fn grace_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (pitch, beat, length) in [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0)] {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(beat + length) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let grace_of = |app: &HirariAmeApp| {
                    let mut graces: Vec<(u8, bool)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.grace))
                        .collect();
                    graces.sort();
                    graces
                };
                let grace_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_grace")
                        .expect("grace button must paint")
                };
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);

                // No selection: feedback, no undo entry minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Select pitch 60: GRACE marks it (one undo entry);
                // pressing again with all-grace selected clears it.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 60)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GRACE MARKED ON 1 NOTES");
                assert_eq!(grace_of(harness.app()), vec![(60, true), (64, false)]);
                harness.refresh().unwrap();

                assert!(harness.click_button(grace_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GRACE CLEARED FROM 1 NOTES");
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);

                // One undo restores the marked state, redo clears.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(grace_of(harness.app()), vec![(60, true), (64, false)]);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(grace_of(harness.app()), vec![(60, false), (64, false)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn stem_button_cycles_override_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let stem_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.stem_up)
                };
                let stem_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.stem_cycle")
                        .expect("stem button must paint")
                };
                assert_eq!(stem_of(harness.app()), Some(None));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM UP ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(Some(true)));
                harness.refresh().unwrap();
                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM DOWN ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(Some(false)));
                harness.refresh().unwrap();
                assert!(harness.click_button(stem_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STEM AUTO ON 1 NOTES");
                assert_eq!(stem_of(harness.app()), Some(None));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(stem_of(harness.app()), Some(Some(false)));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn fermata_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let fermata_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.fermata)
                };
                let fermata_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_fermata")
                        .expect("fermata button must paint")
                };
                assert_eq!(fermata_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(fermata_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FERMATA MARKED ON 1 NOTES");
                assert_eq!(fermata_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(fermata_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FERMATA CLEARED FROM 1 NOTES");
                assert_eq!(fermata_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(fermata_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn drum_lane_name_field_paints_in_drum_mode() {
        // Batch 603: the drum-lane name field paints in drum
        // mode seeded with the selected lane's current label.
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 36, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.drum_mode.set(true);
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let first = app
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                app.selected_note.set(Some(first));
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                harness.refresh().unwrap();
                let nodes = ame_ui::testing::collect_layout_tree(&harness);
                let found = nodes.iter().any(|node| {
                    matches!(
                        &node.kind,
                        ame_ui::view::ViewKind::TextField {
                            submit_action_id,
                            value,
                            ..
                        } if submit_action_id.as_deref() == Some("piano.drum_lane_name")
                            && value == "Bass Drum 1"
                    )
                });
                assert!(
                    found,
                    "drum lane name field must paint in drum mode with the GM label"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn volta_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let volta_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.volta)
                };
                let volta_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_volta1")
                        .expect("volta button must paint")
                };
                assert_eq!(volta_of(harness.app()), Some(0));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(volta_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "1ST ENDING MARKED ON 1 NOTES");
                assert_eq!(volta_of(harness.app()), Some(1));
                harness.refresh().unwrap();
                assert!(harness.click_button(volta_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "1ST ENDING CLEARED FROM 1 NOTES"
                );
                assert_eq!(volta_of(harness.app()), Some(0));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(volta_of(harness.app()), Some(1));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn slur_button_pairs_selection_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let flags_of = |app: &HirariAmeApp| {
                    let mut flags: Vec<(u8, bool, bool)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.slur_start, note.slur_end))
                        .collect();
                    flags.sort();
                    flags
                };
                let slur_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_slur")
                        .expect("slur button must paint")
                };
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(slur_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLUR MARKED ON 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
                harness.refresh().unwrap();
                assert!(harness.click_button(slur_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLUR CLEARED FROM 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, false, false), (64, false, false), (67, false, false)]
                );

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn hairpin_buttons_span_selection_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let roles_of = |app: &HirariAmeApp| {
                    let mut roles: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.hairpin))
                        .collect();
                    roles.sort();
                    roles
                };
                let button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                              action: &str| {
                    harness
                        .find_button_by_action(action)
                        .expect("hairpin button must paint")
                };
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness
                    .click_button(button(&harness, "piano.toggle_cresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Crescendo MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 1), (64, 0), (67, 2)]);
                harness.refresh().unwrap();
                assert!(harness
                    .click_button(button(&harness, "piano.toggle_cresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Crescendo CLEARED FROM 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                harness.refresh().unwrap();
                assert!(harness
                    .click_button(button(&harness, "piano.toggle_decresc"))
                    .unwrap());
                assert_eq!(harness.app().status.get(), "Decrescendo MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(60, 3), (64, 0), (67, 4)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(roles_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn breath_button_marks_and_clears_selected_notes_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                let start = core.beats_to_samples(0.0);
                core.set_midi_note(track, 60, 90, start, core.beats_to_samples(1.0) - start);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let breath_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.breath)
                };
                let breath_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_breath")
                        .expect("breath button must paint")
                };
                assert_eq!(breath_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(breath_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "BREATH MARKED ON 1 NOTES");
                assert_eq!(breath_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(breath_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "BREATH CLEARED FROM 1 NOTES");
                assert_eq!(breath_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(breath_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ottava_button_marks_span_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [72u8, 76, 79] {
                    let start = core.beats_to_samples(f64::from(pitch - 72) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 72) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let roles_of = |app: &HirariAmeApp| {
                    let mut roles: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.ottava))
                        .collect();
                    roles.sort();
                    roles
                };
                let ottava_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_8va")
                        .expect("8va button must paint")
                };
                assert_eq!(roles_of(harness.app()), vec![(72, 0), (76, 0), (79, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(ottava_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "8VA MARKED ON 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(72, 1), (76, 0), (79, 2)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(ottava_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "8VA CLEARED FROM 2 NOTES");
                assert_eq!(roles_of(harness.app()), vec![(72, 0), (76, 0), (79, 0)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(roles_of(harness.app()), vec![(72, 1), (76, 0), (79, 2)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn ornament_button_cycles_marks_with_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for pitch in [60u8, 64, 67] {
                    let start = core.beats_to_samples(f64::from(pitch - 60) / 4.0);
                    core.set_midi_note(
                        track,
                        pitch,
                        90,
                        start,
                        core.beats_to_samples(f64::from(pitch - 60) / 4.0 + 0.2) - start,
                    );
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let ornaments_of = |app: &HirariAmeApp| {
                    let mut marks: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.ornament))
                        .collect();
                    marks.sort();
                    marks
                };
                let ornament_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_ornament")
                        .expect("ornament button must paint")
                };
                assert_eq!(ornaments_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
                let indexes: Vec<usize> = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .enumerate()
                    .filter(|(_, note)| note.track_id == track)
                    .map(|(index, _)| index)
                    .collect();
                harness.app().selected_notes.set(indexes.clone());
                harness.app().selected_note.set(indexes.first().copied());

                assert!(harness.click_button(ornament_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ORNAMENT TRILL ON 3 NOTES");
                assert_eq!(ornaments_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(ornament_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ORNAMENT TURN ON 3 NOTES");
                assert_eq!(ornaments_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(ornaments_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }
