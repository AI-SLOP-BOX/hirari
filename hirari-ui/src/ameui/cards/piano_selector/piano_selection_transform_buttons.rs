use super::*;

fn seeded_transform_app() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
    crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
    let context = ame_ui::app::StateContext::default();
    let mut app = create_app(&context, None, None);
    let core = app.core.clone().expect("headless core must exist");
    let track = core.add_midi_track();
    assert_ne!(track, 0);
    for (pitch, start_beat, length_beats) in [
        (60u8, 0.0f64, 0.25f64),
        (62, 1.0, 0.5),
        (64, 2.0, 0.25),
    ] {
        let start = core.beats_to_samples(start_beat);
        let length = core.beats_to_samples(start_beat + length_beats) - start;
        core.set_midi_note(track, pitch, 100, start, length);
    }
    app.show_genesis.set(false);
    app.workspace_screen.set("MIDI".to_owned());
    app.piano_track.set(track);
    app.refresh_arrange_state(&core);
    assert_eq!(
        app.piano_notes
            .get()
            .iter()
            .filter(|note| note.track_id == track)
            .count(),
        3,
        "seeded notes must mirror into the piano roll"
    );
    app.selected_note.set(Some(0));
    app.selected_notes.set(vec![1, 2]);
    (app, core, track)
}

fn note_rows(app: &HirariAmeApp, track: u32) -> Vec<(u8, f32, f32)> {
    let mut rows: Vec<(u8, f32, f32)> = app
        .piano_notes
        .get()
        .iter()
        .filter(|note| note.track_id == track)
        .map(|note| (note.pitch, note.start_beat, note.length_beats))
        .collect();
    rows.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| a.0.cmp(&b.0))
    });
    rows
}

#[test]
fn retrograde_button_reverses_selected_notes_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let button = harness
                .find_button_by_action("piano.retrograde_selection")
                .expect("retrograde button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "RETROGRADE APPLIED");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].0, 64);
            assert!((rows[0].1 - 0.0).abs() < 0.01);
            assert_eq!(rows[1].0, 62);
            assert!((rows[1].1 - 0.75).abs() < 0.01);
            assert_eq!(rows[2].0, 60);
            assert!((rows[2].1 - 2.0).abs() < 0.01);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = note_rows(harness.app(), track);
            assert_eq!(
                restored
                    .iter()
                    .map(|row| (row.0, row.1))
                    .collect::<Vec<_>>(),
                vec![(60, 0.0), (62, 1.0), (64, 2.0)]
            );
            // Clearing the selection reports feedback instead of changing notes.
            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.retrograde_selection")
                .expect("retrograde button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
            // Locked arrange refuses the transform.
            harness.app().selected_note.set(Some(0));
            harness.app().arrange_locked.set(true);
            let button = harness
                .find_button_by_action("piano.retrograde_selection")
                .expect("retrograde button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("Arrange is locked")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn invert_button_mirrors_selected_pitch_contour_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let before = note_rows(&app, track);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let button = harness
                .find_button_by_action("piano.invert_selection_pitch")
                .expect("invert button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "PITCH INVERTED");
            let rows = note_rows(harness.app(), track);
            assert_eq!(rows.len(), 3);
            assert_eq!(
                rows.iter().map(|row| row.0).collect::<Vec<_>>(),
                vec![64, 62, 60]
            );
            assert!(rows
                .iter()
                .zip(&before)
                .all(|(now, prior)| (now.1 - prior.1).abs() < 0.01
                    && (now.2 - prior.2).abs() < 0.01));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = note_rows(harness.app(), track);
            assert_eq!(
                restored.iter().map(|row| row.0).collect::<Vec<_>>(),
                vec![60, 62, 64]
            );
            // A symmetric single-pitch selection refuses without undo.
            harness.app().selected_note.set(Some(1));
            harness.app().selected_notes.set(Vec::new());
            let depth = core.undo_depth();
            let button = harness
                .find_button_by_action("piano.invert_selection_pitch")
                .expect("invert button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(core.undo_depth(), depth);
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("Invert needs 2+ selected notes with different pitches on this track")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn length_transform_buttons_double_halve_and_fix_selected_notes_with_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            harness.app().arrange_snap_division.set(4.0);
            let grid_samples = core.beats_to_samples(4.0 / 4.0);

            let button = harness
                .find_button_by_action("piano.double_selection_length")
                .expect("double length button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "LENGTH DOUBLED");
            let rows = note_rows(harness.app(), track);
            assert!((rows[0].2 - 0.5).abs() < 0.01, "{rows:?}");
            assert!((rows[1].2 - 1.0).abs() < 0.01, "{rows:?}");
            assert!((rows[2].2 - 0.5).abs() < 0.01, "{rows:?}");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();

            let button = harness
                .find_button_by_action("piano.halve_selection_length")
                .expect("halve length button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "LENGTH HALVED");
            let rows = note_rows(harness.app(), track);
            assert!((rows[0].2 - 0.125).abs() < 0.01, "{rows:?}");
            assert!((rows[1].2 - 0.25).abs() < 0.01, "{rows:?}");
            assert!((rows[2].2 - 0.125).abs() < 0.01, "{rows:?}");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();

            let button = harness
                .find_button_by_action("piano.fixed_selection_length")
                .expect("fixed length button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "FIXED LENGTH APPLIED");
            let fixed_beats = core.samples_to_beats(grid_samples) as f32;
            let rows = note_rows(harness.app(), track);
            for row in &rows {
                assert!((row.2 - fixed_beats).abs() < 0.01, "row {row:?}");
            }
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = note_rows(harness.app(), track);
            assert_eq!(restored.len(), 3);
            for (row, (pitch, start, length)) in restored.iter().zip([
                (60u8, 0.0f32, 0.25f32),
                (62, 1.0, 0.5),
                (64, 2.0, 0.25),
            ]) {
                assert_eq!(row.0, pitch);
                assert!((row.1 - start).abs() < 0.01, "row {row:?}");
                assert!((row.2 - length).abs() < 0.01, "row {row:?}");
            }

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.fixed_selection_length")
                .expect("fixed length button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn velocity_transform_buttons_nudge_and_undo_selected_notes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let velocities = |app: &HirariAmeApp| -> Vec<u8> {
                let mut values: Vec<u8> = app
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| note.velocity)
                    .collect();
                values.sort_unstable();
                values
            };
            assert_eq!(velocities(harness.app()), vec![100, 100, 100]);

            let button = harness
                .find_button_by_action("piano.raise_selection_velocity")
                .expect("raise velocity button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "VELOCITY +10");
            assert_eq!(velocities(harness.app()), vec![110, 110, 110]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(velocities(harness.app()), vec![100, 100, 100]);

            let button = harness
                .find_button_by_action("piano.lower_selection_velocity")
                .expect("lower velocity button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "VELOCITY -10");
            assert_eq!(velocities(harness.app()), vec![90, 90, 90]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(velocities(harness.app()), vec![100, 100, 100]);

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.raise_selection_velocity")
                .expect("raise velocity button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn ramp_transform_buttons_write_crescendo_and_diminuendo_with_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let velocities_by_pitch = |app: &HirariAmeApp| -> Vec<(u8, u8)> {
                let mut rows: Vec<(f32, u8, u8)> = app
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.start_beat, note.pitch, note.velocity))
                    .collect();
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                rows.into_iter().map(|row| (row.1, row.2)).collect()
            };
            assert_eq!(
                velocities_by_pitch(harness.app()),
                vec![(60, 100), (62, 100), (64, 100)]
            );

            let button = harness
                .find_button_by_action("piano.crescendo_selection")
                .expect("crescendo button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "CRESCENDO APPLIED");
            assert_eq!(
                velocities_by_pitch(harness.app()),
                vec![(60, 40), (62, 80), (64, 120)]
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(
                velocities_by_pitch(harness.app()),
                vec![(60, 100), (62, 100), (64, 100)]
            );

            let button = harness
                .find_button_by_action("piano.diminuendo_selection")
                .expect("diminuendo button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "DIMINUENDO APPLIED");
            assert_eq!(
                velocities_by_pitch(harness.app()),
                vec![(60, 120), (62, 80), (64, 40)]
            );
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(
                velocities_by_pitch(harness.app()),
                vec![(60, 100), (62, 100), (64, 100)]
            );

            harness.app().selected_note.set(Some(0));
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.crescendo_selection")
                .expect("crescendo button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some(
                    "Crescendo/Diminuendo needs 2+ selected notes on this track whose velocities would change"
                )
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn octave_transpose_buttons_move_selected_notes_and_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let pitches = |app: &HirariAmeApp| -> Vec<u8> {
                let mut values: Vec<u8> = app
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| note.pitch)
                    .collect();
                values.sort_unstable();
                values
            };
            assert_eq!(pitches(harness.app()), vec![60, 62, 64]);

            let button = harness
                .find_button_by_action("piano.transpose_octave_up")
                .expect("octave up button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED +12");
            assert_eq!(pitches(harness.app()), vec![72, 74, 76]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(pitches(harness.app()), vec![60, 62, 64]);

            let button = harness
                .find_button_by_action("piano.transpose_octave_down")
                .expect("octave down button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "TRANSPOSED -12");
            assert_eq!(pitches(harness.app()), vec![48, 50, 52]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(pitches(harness.app()), vec![60, 62, 64]);

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.transpose_octave_up")
                .expect("octave up button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn dedupe_button_deletes_duplicate_notes_clears_selection_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, core, track) = seeded_transform_app();
            let mut contracts: Vec<hirari_core_bridge::project_contracts::MidiNoteContract> =
                serde_json::from_str(&core.midi_notes_json()).expect("seed notes json");
            let mut duplicate = contracts
                .iter()
                .find(|note| note.track_id == track && note.pitch == 60)
                .expect("seeded pitch 60 note")
                .clone();
            let original_length = duplicate.length_samples;
            duplicate.length_samples = (original_length / 2).max(1);
            duplicate.velocity = 90;
            contracts.push(duplicate);
            assert!(core.replace_midi_note_contracts(contracts, true));
            app.refresh_arrange_state(&core);
            app.selected_note.set(Some(0));
            app.selected_notes
                .set((1..app.piano_notes.get().len()).collect());
            assert_eq!(app.piano_notes.get().len(), 4);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let button = harness
                .find_button_by_action("piano.delete_selection_doubles")
                .expect("dedupe button must paint");
            assert!(harness.click_button(button).unwrap());
            harness.refresh().unwrap();
            assert_eq!(
                harness.app().status.get(),
                "DUPLICATE NOTES DELETED: 1"
            );
            assert_eq!(harness.app().selected_note.get(), None);
            assert!(harness.app().selected_notes.get().is_empty());
            let kept: Vec<(u8, u64, u64, u8)> = {
                let notes = harness.app().piano_notes.get();
                assert_eq!(notes.len(), 3);
                let mut rows: Vec<(u8, u64, u64, u8)> = notes
                    .iter()
                    .map(|note| {
                        (
                            note.pitch,
                            core.beats_to_samples(note.start_beat as f64),
                            core.beats_to_samples((note.start_beat + note.length_beats) as f64),
                            note.velocity,
                        )
                    })
                    .collect();
                rows.sort();
                rows
            };
            assert!(kept.iter().any(|row| row.0 == 60 && row.3 == 100));
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(harness.app().piano_notes.get().len(), 4);

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let button = harness
                .find_button_by_action("piano.delete_selection_doubles")
                .expect("dedupe button must still paint");
            assert!(harness.click_button(button).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn reset_velocity_button_returns_selected_notes_to_100_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let velocities = |app: &HirariAmeApp| -> Vec<u8> {
                let mut values: Vec<u8> = app
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| note.velocity)
                    .collect();
                values.sort_unstable();
                values
            };
            let raise = harness
                .find_button_by_action("piano.raise_selection_velocity")
                .expect("raise button must paint");
            assert!(harness.click_button(raise).unwrap());
            harness.refresh().unwrap();
            assert_eq!(velocities(harness.app()), vec![110, 110, 110]);

            let reset = harness
                .find_button_by_action("piano.reset_selection_velocity")
                .expect("reset velocity button must paint");
            assert!(harness.click_button(reset).unwrap());
            harness.refresh().unwrap();
            assert_eq!(harness.app().status.get(), "VELOCITY RESET TO 100");
            assert_eq!(velocities(harness.app()), vec![100, 100, 100]);
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert_eq!(velocities(harness.app()), vec![110, 110, 110]);

            let reset = harness
                .find_button_by_action("piano.reset_selection_velocity")
                .expect("reset velocity button must still paint");
            assert!(harness.click_button(reset).unwrap());
            harness.refresh().unwrap();
            assert_eq!(velocities(harness.app()), vec![100, 100, 100]);
            let reset = harness
                .find_button_by_action("piano.reset_selection_velocity")
                .expect("reset velocity button must still paint");
            assert!(harness.click_button(reset).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No selected note on this track would change velocity")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn humanize_selection_button_changes_selected_notes_and_undoes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, core, track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            let snapshot = |app: &HirariAmeApp| -> Vec<(u8, f32, f32, u8)> {
                let mut rows: Vec<(u8, f32, f32, u8)> = app
                    .piano_notes
                    .get()
                    .iter()
                    .filter(|note| note.track_id == track)
                    .map(|note| (note.pitch, note.start_beat, note.length_beats, note.velocity))
                    .collect();
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                rows
            };
            let before = snapshot(harness.app());
            let humanize = harness
                .find_button_by_action("piano.humanize_selection")
                .expect("humanize selection button must paint");
            assert!(harness.click_button(humanize).unwrap());
            harness.refresh().unwrap();
            let status = harness.app().status.get();
            assert!(
                status.ends_with("NOTES HUMANIZED"),
                "unexpected status: {status}"
            );
            let after = snapshot(harness.app());
            assert_ne!(after, before, "humanize must change selected notes");
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            let restored = snapshot(harness.app());
            assert_eq!(restored.len(), before.len());
            for (row, original) in restored.iter().zip(before.iter()) {
                assert_eq!(row.0, original.0);
                assert!((row.1 - original.1).abs() < 0.01);
                assert!((row.2 - original.2).abs() < 0.01);
                assert_eq!(row.3, original.3);
            }

            harness.app().selected_note.set(None);
            harness.app().selected_notes.set(Vec::new());
            let humanize = harness
                .find_button_by_action("piano.humanize_selection")
                .expect("humanize selection button must still paint");
            assert!(harness.click_button(humanize).unwrap());
            assert_eq!(
                harness.app().transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
