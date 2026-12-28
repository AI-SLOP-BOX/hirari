
    use super::*;

    fn text_buttons(count: usize) -> Vec<View> {
        (0..count)
            .map(|index| View::Text(format!("B{index}")))
            .collect()
    }

    fn chunk_labels(chunks: &[Vec<View>]) -> Vec<String> {
        chunks
            .iter()
            .flatten()
            .map(|view| match view {
                View::Text(label) => label.clone(),
                _ => panic!("expected text button"),
            })
            .collect()
    }

    #[test]
    fn tool_row_chunks_balance_at_compact_and_wide_counts() {
        // 900px compact: 35 tool buttons (37 minus the two text fields
        // that move to their own row; the lane selector + CLEAR from
        // round-13 F5 are included) over three rows, ceil-sized.
        assert_eq!(piano_tool_row_count(900), 3);
        let chunks = tool_row_chunks(text_buttons(35), piano_tool_row_count(900));
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![12, 12, 11]
        );
        assert_eq!(
            chunk_labels(&chunks),
            (0..35).map(|index| format!("B{index}")).collect::<Vec<_>>(),
            "chunking must preserve button order"
        );
        // 1600px wide: all 41 buttons (tools + groove + text fields)
        // inline over two rows, as before.
        assert_eq!(piano_tool_row_count(1600), 2);
        let chunks = tool_row_chunks(text_buttons(41), piano_tool_row_count(1600));
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![21, 20]
        );
        assert_eq!(
            chunk_labels(&chunks),
            (0..41).map(|index| format!("B{index}")).collect::<Vec<_>>()
        );
        // The compact/wide boundary is exactly 1315px.
        assert_eq!(piano_tool_row_count(1314), 3);
        assert_eq!(piano_tool_row_count(1315), 2);
    }

    #[test]
    fn tool_row_chunks_edge_cases() {
        assert!(tool_row_chunks(Vec::new(), 3).is_empty());
        assert_eq!(
            tool_row_chunks(text_buttons(2), 3)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![1, 1]
        );
        // Zero rows clamps to a single row rather than dropping buttons.
        assert_eq!(
            tool_row_chunks(text_buttons(3), 0)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![3]
        );
    }

    #[test]
    fn groove_extract_cycle_apply_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // Notes played an eighth-note grid step late (0.375 beat
                // against the default 16th snap) so extraction captures a
                // real offset and applying it moves the notes again.
                for (pitch, beat) in [(60u8, 0.375f64), (64, 1.375), (67, 2.375)] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.25);
                    core.set_midi_note(track, pitch, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.arrange_snap_division.set(16.0);
                app.refresh_arrange_state(&core);
                assert!(app.groove_templates.get().is_empty());

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1900,
                    },
                )
                .unwrap();
                let starts_of = |app: &HirariAmeApp| {
                    let mut starts: Vec<f32> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| note.start_beat)
                        .collect();
                    starts.sort_by(|a, b| a.total_cmp(b));
                    starts
                };
                let before = starts_of(harness.app());
                assert_eq!(before.len(), 3, "seeded notes must mirror into the roll");

                let extract = harness
                    .find_button("EXTRACT")
                    .expect("groove extract button must paint");
                assert!(harness.click_button(extract).unwrap());
                harness.refresh().unwrap();
                let templates = harness.app().groove_templates.get();
                assert_eq!(templates.len(), 1, "extraction must publish one template");
                let groove_id = templates[0].id;
                assert_ne!(groove_id, 0);
                assert_eq!(
                    harness.app().groove_selected.get(),
                    groove_id,
                    "extraction must select the new template"
                );
                assert!(
                    harness.app().status.get().starts_with("GROOVE EXTRACTED:"),
                    "extraction must report success in the status line"
                );

                // The cycler wraps 0 -> the only template -> 0 -> template.
                for expected in [0, groove_id] {
                    let cycler = harness
                        .find_button_by_action("piano.groove.cycle")
                        .expect("groove cycler must paint");
                    assert!(harness.click_button(cycler).unwrap());
                    assert_eq!(harness.app().groove_selected.get(), expected);
                    harness.refresh().unwrap();
                }

                let apply = harness
                    .find_button("APPLY")
                    .expect("groove apply button must paint");
                assert!(harness.click_button(apply).unwrap());
                let after = starts_of(harness.app());
                assert_eq!(after.len(), before.len());
                assert!(
                    after
                        .iter()
                        .zip(&before)
                        .any(|(moved, original)| (moved - original).abs() > 0.01),
                    "applying the groove must move notes: before={before:?} after={after:?}"
                );
                assert!(
                    harness.app().status.get().starts_with("GROOVE APPLIED:"),
                    "apply must report success in the status line"
                );

                // One engine undo restores the pre-apply starts exactly.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(starts_of(harness.app()), before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn legato_button_extends_selected_note_to_next_same_pitch_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // Three same-pitch notes a beat apart, each a quarter
                // beat long, so legato on the first fills exactly the
                // gap to the second note's start.
                for beat in [0.0f64, 1.0, 2.0] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + 0.25);
                    core.set_midi_note(track, 60, 100, start, end - start);
                }
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1900,
                    },
                )
                .unwrap();
                let lengths_of = |app: &HirariAmeApp| {
                    let mut notes: Vec<(f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.start_beat, note.length_beats))
                        .collect();
                    notes.sort_by(|a, b| a.0.total_cmp(&b.0));
                    notes
                        .into_iter()
                        .map(|(_, length)| length)
                        .collect::<Vec<_>>()
                };
                let assert_lengths = |app: &HirariAmeApp, expected: &[f32]| {
                    let lengths = lengths_of(app);
                    assert_eq!(lengths.len(), expected.len(), "lengths: {lengths:?}");
                    for (actual, want) in lengths.iter().zip(expected) {
                        assert!(
                            (actual - want).abs() < 0.01,
                            "length {actual} must be within 0.01 of {want}: {lengths:?}"
                        );
                    }
                };
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);

                // No selection yet: feedback, and the notes are untouched.
                let legato = harness
                    .find_button("LEGATO")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
                harness.refresh().unwrap();

                // Locked: refused through the checked-engine report.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.start_beat.abs() < 0.01)
                    .expect("first seeded note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().arrange_locked.set(true);
                let legato = harness
                    .find_button_by_action("piano.legato_selection")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(harness.app().status.get(), "Legato FAILED");
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
                harness.refresh().unwrap();

                // Unlocked: the selected first note extends to the
                // second note's start; the rest keep their lengths.
                harness.app().arrange_locked.set(false);
                let legato = harness
                    .find_button_by_action("piano.legato_selection")
                    .expect("legato button must paint");
                assert!(harness.click_button(legato).unwrap());
                assert_eq!(harness.app().status.get(), "LEGATO APPLIED");
                assert_lengths(harness.app(), &[1.0, 0.25, 0.25]);

                // One engine undo restores the seeded lengths.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_lengths(harness.app(), &[0.25, 0.25, 0.25]);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn controller_lane_selector_switches_repaints_and_clear_empties() {
        use crate::ameui::shell::draw_piano::PianoControllerLane;
        use hirari_core_bridge::project_contracts::{
            ClipControllerEventContract, ClipControllerKind,
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.piano_track.set(track);
                app.refresh_arrange_state(&core);
                let lane_before = crate::ameui::shell::draw_piano::piano_controller_lane();
                crate::ameui::shell::draw_piano::set_piano_controller_lane(
                    PianoControllerLane::Velocity,
                );

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1900,
                    },
                )
                .unwrap();
                let bend_lane = |core: &hirari_core_bridge::HirariCore| {
                    core.clip_controller_events_lane(track, 0, ClipControllerKind::PitchBend)
                };
                let seed_bend = |core: &hirari_core_bridge::HirariCore| {
                    assert!(core.set_clip_controller_events(
                        track,
                        0,
                        ClipControllerKind::PitchBend,
                        vec![ClipControllerEventContract {
                            track_id: track,
                            region_id: 0,
                            kind: ClipControllerKind::PitchBend,
                            sample: 0,
                            value: 123,
                        }],
                    ));
                };

                // Switching to PITCHBEND updates the lane selection and
                // repaints through the feedback slot (GHOST idiom).
                let bend_button = harness
                    .find_button("PITCHBEND")
                    .expect("pitchbend lane button must paint");
                assert!(harness.click_button(bend_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::PitchBend
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Controller lane PITCHBEND")
                );
                harness.refresh().unwrap();

                // CLEAR empties the bend lane through the checked core
                // whole-lane replace and reports it honestly.
                seed_bend(&core);
                assert_eq!(bend_lane(&core).len(), 1);
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert!(
                    bend_lane(&core).is_empty(),
                    "CLEAR must empty the selected controller lane"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "PITCHBEND CLEARED (not undoable): 0 POINTS"
                );
                harness.refresh().unwrap();

                // MOD (CC1) is a distinct lane from pitch bend.
                let mod_button = harness
                    .find_button("MOD")
                    .expect("mod lane button must paint");
                assert!(harness.click_button(mod_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::Mod
                );
                harness.refresh().unwrap();
                assert!(core.set_clip_controller_events(
                    track,
                    0,
                    ClipControllerKind::Cc { number: 1 },
                    vec![ClipControllerEventContract {
                        track_id: track,
                        region_id: 0,
                        kind: ClipControllerKind::Cc { number: 1 },
                        sample: 0,
                        value: 64,
                    }],
                ));
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert!(
                    core.clip_controller_events_lane(
                        track,
                        0,
                        ClipControllerKind::Cc { number: 1 }
                    )
                    .is_empty(),
                    "CLEAR on MOD must empty the CC1 lane"
                );
                assert_eq!(
                    harness.app().status.get(),
                    "MOD CC1 CLEARED (not undoable): 0 POINTS"
                );
                harness.refresh().unwrap();

                // Back on VELOCITY, CLEAR resets every note on the
                // track to the default velocity in one undo entry
                // (the velocity lane has no removable points), and
                // the controller lanes survive untouched.
                seed_bend(&core);
                for (pitch, velocity, beat) in [(60u8, 64u8, 0.0f64), (64u8, 32u8, 1.0)] {
                    let start = core.beats_to_samples(beat);
                    core.set_midi_note(
                        track,
                        pitch,
                        velocity,
                        start,
                        core.beats_to_samples(beat + 1.0) - start,
                    );
                }
                harness.app().refresh_arrange_state(&core);
                let velocity_button = harness
                    .find_button("VELOCITY")
                    .expect("velocity lane button must paint");
                assert!(harness.click_button(velocity_button).unwrap());
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane(),
                    PianoControllerLane::Velocity
                );
                harness.refresh().unwrap();
                let clear_button = harness
                    .find_button_by_action("piano.controller_lane_clear")
                    .expect("clear lane button must paint");
                assert!(harness.click_button(clear_button).unwrap());
                assert_eq!(
                    bend_lane(&core).len(),
                    1,
                    "CLEAR with the velocity lane selected must not touch controller lanes"
                );
                let velocities_of = |app: &HirariAmeApp| {
                    let mut velocities: Vec<u8> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| note.velocity)
                        .collect();
                    velocities.sort_unstable();
                    velocities
                };
                assert_eq!(velocities_of(harness.app()), vec![100, 100]);
                assert_eq!(
                    harness.app().status.get(),
                    "VELOCITY CLEARED: 2 NOTES RESET TO 100"
                );
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(velocities_of(harness.app()), vec![32, 64]);

                crate::ameui::shell::draw_piano::set_piano_controller_lane(lane_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn split_button_cuts_selected_notes_at_playhead_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                // A two-note chord spanning beats 0..2 plus a later
                // note the split must never touch.
                for (pitch, beat, length) in
                    [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0), (67, 3.0, 1.0)]
                {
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
                        height: 1900,
                    },
                )
                .unwrap();
                let shapes_of = |app: &HirariAmeApp| {
                    let mut shapes: Vec<(u8, f32, f32)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.start_beat, note.length_beats))
                        .collect();
                    shapes.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                    shapes
                        .into_iter()
                        .map(|(pitch, start, length)| {
                            (
                                pitch,
                                (start * 100.0).round() / 100.0,
                                (length * 100.0).round() / 100.0,
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let initial = vec![(60, 0.0, 2.0), (64, 0.0, 2.0), (67, 3.0, 1.0)];
                assert_eq!(shapes_of(harness.app()), initial);
                let split_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    harness
                        .find_button_by_action("piano.split_selection")
                        .expect("split button must paint")
                };

                // No selection: feedback, and no undo entry is minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Selection with the playhead outside it: refused, no
                // replace and no undo entry.
                let first = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 60)
                    .expect("first chord note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().playhead_beats.set(3.5);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Playhead not inside selected note")
                );
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Locked: refused through the checked-engine report,
                // and the selection survives the refusal.
                harness.app().playhead_beats.set(1.0);
                harness.app().arrange_locked.set(true);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(harness.app().status.get(), "Split note FAILED");
                assert_eq!(shapes_of(harness.app()), initial);
                assert_eq!(harness.app().selected_note.get(), Some(first));
                harness.refresh().unwrap();

                // Unlocked with both chord notes selected (primary +
                // Shift extra): one press cuts both at beat 1 as one
                // undo transaction and clears the stale selection.
                harness.app().arrange_locked.set(false);
                let second = harness
                    .app()
                    .piano_notes
                    .get()
                    .iter()
                    .position(|note| note.track_id == track && note.pitch == 64)
                    .expect("second chord note must mirror into the roll");
                harness.app().selected_note.set(Some(first));
                harness.app().selected_notes.set(vec![second]);
                assert!(harness.click_button(split_button(&harness)).unwrap());
                assert_eq!(
                    harness.app().status.get(),
                    "NOTE SPLIT AT 1.00 BEATS: 2 NOTES"
                );
                let split_shapes = vec![
                    (60, 0.0, 1.0),
                    (64, 0.0, 1.0),
                    (60, 1.0, 1.0),
                    (64, 1.0, 1.0),
                    (67, 3.0, 1.0),
                ];
                assert_eq!(shapes_of(harness.app()), split_shapes);
                assert_eq!(harness.app().selected_note.get(), None);
                assert!(harness.app().selected_notes.get().is_empty());

                // One engine undo restores the unsplit chord, redo
                // replays the split.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(shapes_of(harness.app()), initial);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(shapes_of(harness.app()), split_shapes);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn voice_buttons_assign_selected_notes_voice_and_undo() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (pitch, beat, length) in
                    [(60u8, 0.0f64, 2.0f64), (64, 0.0, 2.0), (67, 3.0, 1.0)]
                {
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
                        height: 1900,
                    },
                )
                .unwrap();
                let voices_of = |app: &HirariAmeApp| {
                    let mut voices: Vec<(u8, u8)> = app
                        .piano_notes
                        .get()
                        .iter()
                        .filter(|note| note.track_id == track)
                        .map(|note| (note.pitch, note.voice))
                        .collect();
                    voices.sort();
                    voices
                };
                let index_of = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                pitch: u8| {
                    harness
                        .app()
                        .piano_notes
                        .get()
                        .iter()
                        .position(|note| note.track_id == track && note.pitch == pitch)
                        .expect("note must mirror into the roll")
                };
                let voice_button = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>,
                                    voice: u8| {
                    harness
                        .find_button_by_action(&format!("piano.assign_voice.{voice}"))
                        .expect("voice button must paint")
                };
                assert_eq!(voices_of(harness.app()), vec![(60, 0), (64, 0), (67, 0)]);

                // No selection: feedback, and no undo entry is minted.
                let top_before = core.undo_top_name();
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("No note selected")
                );
                assert_eq!(core.undo_top_name(), top_before);
                harness.refresh().unwrap();

                // Primary-only selection: V2 assigns voice 2 to pitch
                // 60 as one undo transaction; the selection relocates
                // by value onto the republished note.
                let first = index_of(&harness, 60);
                harness.app().selected_note.set(Some(first));
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(harness.app().status.get(), "VOICE 2 ASSIGNED TO 1 NOTES");
                assert_eq!(voices_of(harness.app()), vec![(60, 1), (64, 0), (67, 0)]);
                let retained = harness
                    .app()
                    .selected_note
                    .get()
                    .expect("selection must survive the assign");
                assert_eq!(harness.app().piano_notes.get()[retained].pitch, 60);
                harness.refresh().unwrap();

                // Re-assigning the same voice refuses without a new
                // undo entry.
                let top_after_assign = core.undo_top_name();
                assert!(harness.click_button(voice_button(&harness, 2)).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Selected notes already in voice 2")
                );
                assert_eq!(core.undo_top_name(), top_after_assign);
                harness.refresh().unwrap();

                // Primary + Shift extra: V3 assigns both notes in one
                // press; the unselected note keeps voice 1.
                let second = index_of(&harness, 64);
                harness.app().selected_notes.set(vec![second]);
                assert!(harness.click_button(voice_button(&harness, 3)).unwrap());
                assert_eq!(harness.app().status.get(), "VOICE 3 ASSIGNED TO 2 NOTES");
                assert_eq!(voices_of(harness.app()), vec![(60, 2), (64, 2), (67, 0)]);

                // One engine undo restores the pre-V3 voices, redo
                // replays the assign.
                core.undo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(voices_of(harness.app()), vec![(60, 1), (64, 0), (67, 0)]);
                core.redo();
                harness.app().refresh_arrange_state(&core);
                assert_eq!(voices_of(harness.app()), vec![(60, 2), (64, 2), (67, 0)]);
            })
            .unwrap()
            .join()
            .unwrap();
    }
