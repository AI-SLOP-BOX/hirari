use super::*;

#[test]
fn midi_selection_transform_menu_and_palette_actions_run_with_undo() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (mut app, core, track) = seeded_transform_app();
            let table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
            let edit_submenu = table
                .iter()
                .find(|(name, _)| name == "Edit")
                .and_then(|(_, items)| {
                    items
                        .iter()
                        .find(|item| item.label == "MIDI Selection")
                        .map(|item| &item.submenu)
                })
                .expect("Edit menu must carry the MIDI Selection submenu");
            for action_id in [
                "edit.midi_transform.retrograde",
                "edit.midi_transform.invert_pitch",
                "edit.midi_transform.length_double",
                "edit.midi_transform.length_halve",
                "edit.midi_transform.length_fixed",
                "edit.midi_transform.velocity_up",
                "edit.midi_transform.velocity_down",
                "edit.midi_transform.crescendo",
                "edit.midi_transform.diminuendo",
                "edit.midi_transform.octave_down",
                "edit.midi_transform.octave_up",
                "edit.midi_transform.delete_doubles",
                "edit.midi_transform.reset_velocity",
                "edit.midi_transform.humanize",
                "edit.midi_transform.quantize_starts",
                "edit.midi_transform.quantize_ends",
                "edit.midi_transform.duplicate",
            ] {
                assert!(
                    edit_submenu.iter().any(|item| item.action_id == action_id),
                    "MIDI Selection submenu must carry {action_id}"
                );
            }
            assert!(
                edit_submenu
                    .iter()
                    .any(|item| item.action_id == "edit.midi_transform.retrograde" && !item.disabled),
                "selection transform must be enabled with a MIDI selection"
            );
            app.arrange_locked.set(true);
            let locked_table = HirariAmeApp::build_menu_table(&app.menu_snapshot());
            let locked_item = locked_table
                .iter()
                .find(|(name, _)| name == "Edit")
                .and_then(|(_, items)| {
                    items
                        .iter()
                        .find(|item| item.label == "MIDI Selection")
                        .and_then(|item| {
                            item.submenu
                                .iter()
                                .find(|item| item.action_id == "edit.midi_transform.retrograde")
                        })
                })
                .expect("locked MIDI Selection item");
            assert!(locked_item.disabled, "locked arrange must disable transforms");
            app.arrange_locked.set(false);

            ame_ui::app::App::on_native_menu_action(
                &mut app,
                "edit.midi_transform.retrograde",
            );
            assert_eq!(app.status.get(), "RETROGRADE APPLIED");
            let rows = note_rows(&app, track);
            assert_eq!(rows.iter().map(|row| row.0).collect::<Vec<_>>(), vec![64, 62, 60]);
            for (row, expected_start) in rows.iter().zip([0.0f32, 0.75, 2.0]) {
                assert!((row.1 - expected_start).abs() < 0.01, "{row:?}");
            }
            core.undo();
            app.refresh_arrange_state(&core);
            let restored = note_rows(&app, track);
            assert_eq!(
                restored.iter().map(|row| row.0).collect::<Vec<_>>(),
                vec![60, 62, 64]
            );
            for (row, expected_start) in restored.iter().zip([0.0f32, 1.0, 2.0]) {
                assert!((row.1 - expected_start).abs() < 0.01, "{row:?}");
            }

            app.arrange_snap_division.set(4.0);
            ame_ui::app::App::on_native_menu_action(
                &mut app,
                "edit.midi_transform.duplicate",
            );
            assert_eq!(app.status.get(), "3 NOTES DUPLICATED");
            assert_eq!(app.selected_note.get(), None);
            assert_eq!(note_rows(&app, track).len(), 6);
            core.undo();
            app.refresh_arrange_state(&core);

            app.selected_note.set(None);
            app.selected_notes.set(Vec::new());
            ame_ui::app::App::on_native_menu_action(
                &mut app,
                "edit.midi_transform.humanize",
            );
            assert_eq!(
                app.transport_feedback.get().as_deref(),
                Some("No note selected")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
