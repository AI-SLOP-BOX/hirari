

#[cfg(test)]
mod tests {
    use super::*;

    /// One named transaction wrapping a tempo change: the name becomes
    /// the history entry's label and the tempo the observable marker.
    fn seed_named_tempo(core: &HirariCore, name: &str, bpm: f32) {
        core.begin_undo_transaction(name);
        assert!(
            core.set_tempo(bpm),
            "seed tempo change for {name} must apply"
        );
        assert!(
            core.end_undo_transaction(),
            "seed transaction {name} must commit one entry"
        );
    }

    fn history_index_of_name(core: &HirariCore, name: &str) -> i64 {
        let history =
            parse_undo_history(&core.undo_history_json()).expect("seeded history must parse");
        history
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.index)
            .unwrap_or_else(|| panic!("{name} must list in the history, got {:?}", history.entries))
    }

    #[test]
    fn jump_delta_walks_back_forward_stays_and_clamps_to_depth() {
        // Backwards: current 2 → target 0 undoes twice.
        assert_eq!(undo_jump_delta(2, 0, 3, 0), -2);
        // Forwards over redoable future steps.
        assert_eq!(undo_jump_delta(0, 2, 1, 2), 2);
        // Onto the current entry: no-op.
        assert_eq!(undo_jump_delta(1, 1, 2, 1), 0);
        // Everything undone (cursor -1), first future step is one redo.
        assert_eq!(undo_jump_delta(-1, 0, 0, 1), 1);
        // Stale targets clamp to what the stacks hold, never past them.
        assert_eq!(undo_jump_delta(2, 0, 1, 0), -1);
        assert_eq!(undo_jump_delta(0, 5, 1, 2), 2);
        assert_eq!(undo_jump_delta(-1, 0, 0, 0), 0);
    }

    #[test]
    fn visible_window_anchors_on_the_cursor_and_never_exceeds_the_slot_count() {
        let entries: Vec<UndoHistoryEntryRow> = (0..30i64)
            .map(|index| UndoHistoryEntryRow {
                index,
                name: format!("step {index}"),
                timestamp_ms: None,
            })
            .collect();
        // Cursor in the middle: a full window around it, current inside.
        let (start, window) = history_visible_window(&entries, 20, None, None);
        assert_eq!(window.len(), HISTORY_VISIBLE_ROWS);
        assert_eq!(start, 12);
        assert!(window.iter().any(|entry| entry.index == 20));
        // Cursor at the end clamps to the last full window.
        let (start, window) = history_visible_window(&entries, 29, None, None);
        assert_eq!(start, 30 - HISTORY_VISIBLE_ROWS);
        assert_eq!(window.last().expect("window").index, 29);
        // Nothing applied yet (cursor -1): the first window.
        let (start, window) = history_visible_window(&entries, -1, None, None);
        assert_eq!(start, 0);
        assert_eq!(window.len(), HISTORY_VISIBLE_ROWS);
        // Short histories show whole.
        let (start, window) = history_visible_window(&entries[..3], 1, None, None);
        assert_eq!(start, 0);
        assert_eq!(window.len(), 3);
    }

    #[test]
    fn manual_page_applies_only_while_the_cursor_stays_put() {
        let entries: Vec<UndoHistoryEntryRow> = (0..30i64)
            .map(|index| UndoHistoryEntryRow {
                index,
                name: format!("step {index}"),
                timestamp_ms: None,
            })
            .collect();
        // A manual page taken at the still-current cursor paints from
        // its recorded start, even away from the cursor.
        let (start, window) = history_visible_window(&entries, 20, Some(20), Some(0));
        assert_eq!(start, 0);
        assert_eq!(window.first().expect("window").index, 0);
        assert_eq!(window.len(), HISTORY_VISIBLE_ROWS);
        // Once the cursor moves (a jump, or an undo/redo elsewhere) the
        // manual page is dropped and the window follows the cursor again.
        let (start, window) = history_visible_window(&entries, 21, Some(20), Some(0));
        assert_eq!(start, 13);
        assert!(window.iter().any(|entry| entry.index == 21));
        // A stale manual start past the end clamps to the last full window.
        let (start, window) = history_visible_window(&entries, 20, Some(20), Some(999));
        assert_eq!(start, 30 - HISTORY_VISIBLE_ROWS);
        assert_eq!(window.last().expect("window").index, 29);
    }

    #[test]
    fn page_buttons_step_one_window_from_the_painted_start() {
        // NEXT from an unaligned follow-window start steps a full window.
        assert_eq!(
            history_next_page_start(12, 30),
            Some(12 + HISTORY_VISIBLE_ROWS)
        );
        // The last full window has no NEXT after it.
        assert_eq!(history_next_page_start(30 - HISTORY_VISIBLE_ROWS, 30), None);
        assert_eq!(history_next_page_start(0, HISTORY_VISIBLE_ROWS), None);
        // PREVIOUS saturates at the first entry from an unaligned start.
        assert_eq!(history_previous_page_start(12), Some(0));
        assert_eq!(
            history_previous_page_start(2 * HISTORY_VISIBLE_ROWS),
            Some(HISTORY_VISIBLE_ROWS)
        );
        assert_eq!(history_previous_page_start(0), None);
    }

    #[test]
    fn jump_to_older_entry_restores_that_point_and_future_entry_redoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                seed_named_tempo(&core, "History Step Alpha", 91.0);
                seed_named_tempo(&core, "History Step Beta", 101.0);
                seed_named_tempo(&core, "History Step Gamma", 111.0);
                let alpha_index = history_index_of_name(&core, "History Step Alpha");
                let gamma_index = history_index_of_name(&core, "History Step Gamma");
                assert_eq!(core.get_tempo(), 111.0);

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // The PROJECT page stacks several cards above
                        // this one; tall enough that its rows paint.
                        height: 4000,
                    },
                )
                .unwrap();
                let alpha_button = harness
                    .find_button_by_action(&format!("history.jump.{alpha_index}"))
                    .expect("older history entry must paint as a jump button");
                let _ = harness.click_button(alpha_button);
                assert_eq!(
                    harness.app().transport_feedback.get(),
                    None,
                    "a clean jump must not report failure"
                );
                assert_eq!(
                    core.get_tempo(),
                    91.0,
                    "jumping to Alpha must restore the tempo Alpha set"
                );
                let history = parse_undo_history(&core.undo_history_json())
                    .expect("history must parse after the jump");
                assert_eq!(history.current_index, alpha_index);
                assert_eq!(
                    harness.app().status.get(),
                    "UNDO HISTORY · History Step Alpha"
                );

                // The future (redo-side) entry replays back the other way.
                let _ = harness.refresh();
                let gamma_button = harness
                    .find_button_by_action(&format!("history.jump.{gamma_index}"))
                    .expect("future history entry must paint as a jump button");
                let _ = harness.click_button(gamma_button);
                assert_eq!(core.get_tempo(), 111.0);
                let history = parse_undo_history(&core.undo_history_json())
                    .expect("history must parse after the forward jump");
                assert_eq!(history.current_index, gamma_index);
                assert_eq!(history.redo_depth, 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn clicking_the_current_entry_is_a_noop() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                seed_named_tempo(&core, "History Step Alpha", 91.0);
                seed_named_tempo(&core, "History Step Beta", 101.0);
                let beta_index = history_index_of_name(&core, "History Step Beta");
                let depths_before = (core.undo_depth(), core.redo_depth(), core.get_tempo());

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                let current_button = harness
                    .find_button_by_action(&format!("history.jump.{beta_index}"))
                    .expect("current entry must paint as a (highlighted) jump button");
                let clicked = harness.click_button(current_button);
                assert_eq!(
                    (core.undo_depth(), core.redo_depth(), core.get_tempo()),
                    depths_before,
                    "clicking the current entry must not move history (click={clicked:?})"
                );
                assert_eq!(harness.app().transport_feedback.get(), None);
                assert_eq!(
                    harness.app().status.get(),
                    "UNDO HISTORY · History Step Beta"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Seeds one more step than the fixed slots paint: the follow
    /// window (anchored on the latest step) leaves the first step
    /// unpainted, PREVIOUS STEPS pages it into the slots without
    /// moving the cursor, and clicking it jumps there — after which
    /// the window follows the new cursor again.
    #[test]
    fn paging_reaches_steps_outside_the_follow_window() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                for index in 0..=HISTORY_VISIBLE_ROWS {
                    seed_named_tempo(
                        &core,
                        &format!("History Overflow {index}"),
                        90.0 + index as f32,
                    );
                }
                let first_index = history_index_of_name(&core, "History Overflow 0");
                let last_index = history_index_of_name(
                    &core,
                    &format!("History Overflow {HISTORY_VISIBLE_ROWS}"),
                );

                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 4000,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_button_by_action(&format!("history.jump.{first_index}"))
                        .is_none(),
                    "the first step must start outside the follow window"
                );

                // PREVIOUS STEPS pages the first step into the slots; the
                // recorded page is tied to the cursor it was taken at.
                let previous_button = harness
                    .find_button_by_action("history.previous_page")
                    .expect("previous paging button must paint");
                assert!(harness.click_button(previous_button).unwrap());
                assert_eq!(
                    history_page_state().0,
                    Some(last_index),
                    "PREVIOUS STEPS must record its manual page at the current cursor"
                );
                assert_eq!(
                    core.get_tempo(),
                    90.0 + HISTORY_VISIBLE_ROWS as f32,
                    "paging alone must not jump the history cursor"
                );
                harness.refresh().unwrap();
                let first_button = harness
                    .find_button_by_action(&format!("history.jump.{first_index}"))
                    .expect("the paged-in first step must paint as a jump button");
                assert!(harness.click_button(first_button).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get(),
                    None,
                    "a clean jump must not report failure"
                );
                assert_eq!(
                    core.get_tempo(),
                    90.0,
                    "jumping to the first step must restore the tempo it set"
                );
                let history = parse_undo_history(&core.undo_history_json())
                    .expect("history must parse after the jump");
                assert_eq!(history.current_index, first_index);
                assert_eq!(
                    harness.app().status.get(),
                    "UNDO HISTORY · History Overflow 0"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
