use super::*;
use ame_ui::event::KeyModifiers;

#[test]
fn step_input_toolbar_inserts_notes_and_advances_playhead() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            use crate::ameui::shell::draw_piano::{
                piano_step_input_enabled, set_piano_step_input, set_piano_step_input_octave,
                step_piano_input_octave,
            };
            set_piano_step_input(false);
            set_piano_step_input_octave(4);
            let (mut app, core, track) = seeded_transform_app();
            app.playhead_beats.set(0.0);
            app.arrange_snap_division.set(4.0);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1600,
                },
            )
            .unwrap();
            let track_note_count =
                |app: &HirariAmeApp| app.piano_notes.get().iter().filter(|n| n.track_id == track).count();
            let before = track_note_count(harness.app());
            let toggle = harness
                .find_button_by_action("piano.step_input.toggle")
                .expect("STEP IN toggle must paint in the edit row");
            assert!(harness.click_button(toggle).unwrap());
            harness.refresh().unwrap();
            assert!(piano_step_input_enabled());
            assert_eq!(harness.app().status.get(), "STEP INPUT ON");
            // Toolbar is hidden until step mode is active.
            let c4 = harness
                .find_button_by_action("piano.step_input.note.60")
                .expect("C4 step key must paint while active");
            assert!(harness.click_button(c4).unwrap());
            harness.refresh().unwrap();
            assert_eq!(track_note_count(harness.app()), before + 1);
            let inserted = harness
                .app()
                .piano_notes
                .get()
                .into_iter()
                .find(|n| {
                    n.track_id == track
                        && n.pitch == 60
                        && n.start_beat == 0.0
                        && (n.length_beats - 1.0).abs() < 1.0e-3
                })
                .expect("C4 inserted at beat 0 with one-step length");
            assert_eq!(inserted.velocity, 100);
            assert!((harness.app().playhead_beats.get() - 1.0).abs() < 1.0e-6);
            assert_eq!(harness.app().status.get(), "STEP IN C4 @ 0.00 → 1.00");
            // D4 lands at the advanced playhead (beat 1), then REST
            // advances without writing a note.
            let d4 = harness
                .find_button_by_action("piano.step_input.note.62")
                .expect("D4 step key must paint");
            assert!(harness.click_button(d4).unwrap());
            harness.refresh().unwrap();
            assert!((harness.app().playhead_beats.get() - 2.0).abs() < 1.0e-6);
            assert!(harness.app().piano_notes.get().iter().any(|n| {
                n.track_id == track && n.pitch == 62 && (n.start_beat - 1.0).abs() < 1.0e-3
            }));
            let rest = harness
                .find_button_by_action("piano.step_input.rest")
                .expect("REST must paint");
            assert!(harness.click_button(rest).unwrap());
            harness.refresh().unwrap();
            assert!((harness.app().playhead_beats.get() - 3.0).abs() < 1.0e-6);
            assert_eq!(track_note_count(harness.app()), before + 2);
            assert_eq!(harness.app().status.get(), "STEP REST → 3.00");
            // Octave up moves the key row to C5..B5 (pitch 72..83).
            let oct_up = harness
                .find_button_by_action("piano.step_input.octave_up")
                .expect("OCT+ must paint");
            assert!(harness.click_button(oct_up).unwrap());
            harness.refresh().unwrap();
            let c5 = harness
                .find_button_by_action("piano.step_input.note.72")
                .expect("octave 5 row must paint after OCT+");
            assert!(harness.click_button(c5).unwrap());
            harness.refresh().unwrap();
            assert!((harness.app().playhead_beats.get() - 4.0).abs() < 1.0e-6);
            assert!(harness.app().piano_notes.get().iter().any(|n| {
                n.track_id == track && n.pitch == 72 && (n.start_beat - 3.0).abs() < 1.0e-3
            }));
            // Each insert is its own undo entry.
            core.undo();
            harness.app().refresh_arrange_state(&core);
            harness.refresh().unwrap();
            assert!(!harness
                .app()
                .piano_notes
                .get()
                .iter()
                .any(|n| n.track_id == track && n.pitch == 72));
            // Toggle off hides the toolbar again.
            let toggle = harness
                .find_button_by_action("piano.step_input.toggle")
                .expect("toggle must still paint");
            assert!(harness.click_button(toggle).unwrap());
            harness.refresh().unwrap();
            assert!(!piano_step_input_enabled());
            assert_eq!(harness.app().status.get(), "STEP INPUT OFF");
            assert!(harness
                .find_button_by_action("piano.step_input.note.60")
                .is_none());
            set_piano_step_input_octave(step_piano_input_octave(0).min(4));
            set_piano_step_input(false);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn step_input_qwerty_keys_insert_and_lock_refuses() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            use crate::ameui::shell::draw_piano::{
                set_piano_step_input, set_piano_step_input_octave,
            };
            set_piano_step_input(true);
            set_piano_step_input_octave(4);
            let (mut app, core, track) = seeded_transform_app();
            app.playhead_beats.set(0.0);
            app.arrange_snap_division.set(4.0);
            let before = app
                .piano_notes
                .get()
                .iter()
                .filter(|n| n.track_id == track)
                .count();
            // A .. K map to C4 .. C5 through the same insert path.
            assert!(<HirariAmeApp as ame_ui::app::App>::on_shortcut(
                &mut app,
                "a",
                KeyModifiers::default()
            ));
            assert_eq!(
                app.status.get(),
                "STEP IN C4 @ 0.00 → 1.00"
            );
            assert!((app.playhead_beats.get() - 1.0).abs() < 1.0e-6);
            assert!(<HirariAmeApp as ame_ui::app::App>::on_shortcut(
                &mut app,
                "K",
                KeyModifiers::default()
            ));
            assert!(app.piano_notes.get().iter().any(|n| {
                n.track_id == track
                    && n.pitch == 72
                    && (n.start_beat - 1.0).abs() < 1.0e-3
                    && (n.length_beats - 1.0).abs() < 1.0e-3
            }));
            assert!((app.playhead_beats.get() - 2.0).abs() < 1.0e-6);
            let after_keys = app
                .piano_notes
                .get()
                .iter()
                .filter(|n| n.track_id == track)
                .count();
            assert_eq!(after_keys, before + 2);
            // Shifted keys belong to the normal shortcut table, not step input.
            let _ = <HirariAmeApp as ame_ui::app::App>::on_shortcut(
                &mut app,
                "s",
                KeyModifiers {
                    shift: true,
                    ..KeyModifiers::default()
                },
            );
            assert_eq!(
                app.piano_notes
                    .get()
                    .iter()
                    .filter(|n| n.track_id == track)
                    .count(),
                after_keys
            );
            // Locked arrange refuses the insert and keeps the playhead put.
            app.arrange_locked.set(true);
            let playhead = app.playhead_beats.get();
            assert!(!app.piano_step_insert_note(64));
            assert_eq!(app.status.get(), "STEP INPUT: ARRANGE LOCKED");
            assert_eq!(app.playhead_beats.get(), playhead);
            app.arrange_locked.set(false);
            // Undo removes the two keyboard-inserted notes.
            core.undo();
            core.undo();
            app.refresh_arrange_state(&core);
            assert_eq!(
                app.piano_notes
                    .get()
                    .iter()
                    .filter(|n| n.track_id == track)
                    .count(),
                before
            );
            set_piano_step_input(false);
            set_piano_step_input_octave(4);
        })
        .unwrap()
        .join()
        .unwrap();
}
