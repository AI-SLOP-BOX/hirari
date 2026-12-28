

    #[test]
    fn arpeggio_button_marks_and_clears_selected_notes_with_undo() {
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
                let arpeggio_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.arpeggio)
                };
                let arpeggio_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_arpeggio")
                        .expect("arpeggio button must paint")
                };
                assert_eq!(arpeggio_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(arpeggio_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ARPEGGIO MARKED ON 1 NOTES");
                assert_eq!(arpeggio_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(arpeggio_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "ARPEGGIO CLEARED FROM 1 NOTES");
                assert_eq!(arpeggio_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(arpeggio_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn tremolo_button_cycles_slashes_with_undo() {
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
                let counts_of = |app: &HirariAmeApp| {
                    let mut counts: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.tremolo))
                        .collect();
                    counts.sort();
                    counts
                };
                let tremolo_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_tremolo")
                        .expect("tremolo button must paint")
                };
                assert_eq!(counts_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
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

                assert!(harness.click_button(tremolo_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "TREMOLO 1 SLASH ON 3 NOTES");
                assert_eq!(counts_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(tremolo_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "TREMOLO 2 SLASH ON 3 NOTES");
                assert_eq!(counts_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(counts_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn gliss_button_pairs_selection_and_undoes() {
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
                        .map(|note| (note.pitch, note.gliss_start, note.gliss_end))
                        .collect();
                    flags.sort();
                    flags
                };
                let gliss_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_gliss")
                        .expect("gliss button must paint")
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

                assert!(harness.click_button(gliss_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GLISSANDO MARKED ON 2 NOTES");
                assert_eq!(
                    flags_of(harness.app()),
                    vec![(60, true, false), (64, false, false), (67, false, true)]
                );
                harness.refresh().unwrap();
                assert!(harness.click_button(gliss_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "GLISSANDO CLEARED FROM 2 NOTES");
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
    fn cue_button_marks_and_clears_selected_notes_with_undo() {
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
                let cue_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.cue)
                };
                let cue_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_cue")
                        .expect("cue button must paint")
                };
                assert_eq!(cue_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(cue_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "CUE MARKED ON 1 NOTES");
                assert_eq!(cue_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(cue_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "CUE CLEARED FROM 1 NOTES");
                assert_eq!(cue_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(cue_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn harmonic_button_marks_and_clears_selected_notes_with_undo() {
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
                let harmonic_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.harmonic)
                };
                let harmonic_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_harmonic")
                        .expect("harmonic button must paint")
                };
                assert_eq!(harmonic_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(harmonic_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "HARMONIC MARKED ON 1 NOTES");
                assert_eq!(harmonic_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(harmonic_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "HARMONIC CLEARED FROM 1 NOTES");
                assert_eq!(harmonic_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(harmonic_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn fingering_button_cycles_digits_with_undo() {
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
                let digits_of = |app: &HirariAmeApp| {
                    let mut digits: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.fingering))
                        .collect();
                    digits.sort();
                    digits
                };
                let fingering_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_fingering")
                        .expect("fingering button must paint")
                };
                assert_eq!(digits_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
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

                assert!(harness.click_button(fingering_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FINGERING 1 ON 3 NOTES");
                assert_eq!(digits_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(fingering_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "FINGERING 2 ON 3 NOTES");
                assert_eq!(digits_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(digits_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn let_ring_button_marks_and_clears_selected_notes_with_undo() {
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
                let let_ring_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.let_ring)
                };
                let let_ring_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_let_ring")
                        .expect("let-ring button must paint")
                };
                assert_eq!(let_ring_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(let_ring_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "LET-RING MARKED ON 1 NOTES");
                assert_eq!(let_ring_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(let_ring_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "LET-RING CLEARED FROM 1 NOTES");
                assert_eq!(let_ring_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(let_ring_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn slash_head_button_marks_and_clears_selected_notes_with_undo() {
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
                let slash_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.slash_head)
                };
                let slash_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_slash_head")
                        .expect("slash-head button must paint")
                };
                assert_eq!(slash_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(slash_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "SLASH HEAD MARKED ON 1 NOTES");
                assert_eq!(slash_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(slash_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "SLASH HEAD CLEARED FROM 1 NOTES"
                );
                assert_eq!(slash_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(slash_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn string_number_button_cycles_digits_with_undo() {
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
                let strings_of = |app: &HirariAmeApp| {
                    let mut strings: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.string_number))
                        .collect();
                    strings.sort();
                    strings
                };
                let string_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.cycle_string_number")
                        .expect("string button must paint")
                };
                assert_eq!(strings_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);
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

                assert!(harness.click_button(string_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STRING 1 ON 3 NOTES");
                assert_eq!(strings_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
                harness.refresh().unwrap();
                assert!(harness.click_button(string_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "STRING 2 ON 3 NOTES");
                assert_eq!(strings_of(harness.app()), vec![(60, 2), (64, 2), (67, 2)]);

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(strings_of(harness.app()), vec![(60, 1), (64, 1), (67, 1)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn paren_button_marks_and_clears_selected_notes_with_undo() {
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
                let paren_of = |app: &HirariAmeApp| {
                    app.piano_notes
                        .get()
                        .iter()
                        .find(|note| note.track_id == track)
                        .map(|note| note.parenthesized)
                };
                let paren_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.toggle_parenthesized")
                        .expect("paren button must paint")
                };
                assert_eq!(paren_of(harness.app()), Some(false));
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track)
                    .expect("note must mirror into the roll");
                harness.app().selected_note.set(Some(first));

                assert!(harness.click_button(paren_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "PARENTHESIZED MARKED ON 1 NOTES"
                );
                assert_eq!(paren_of(harness.app()), Some(true));
                harness.refresh().unwrap();
                assert!(harness.click_button(paren_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "PARENTHESIZED CLEARED FROM 1 NOTES"
                );
                assert_eq!(paren_of(harness.app()), Some(false));

                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(paren_of(harness.app()), Some(true));
            })
            .unwrap()
            .join()
            .unwrap();
    }
