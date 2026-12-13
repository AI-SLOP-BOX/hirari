//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One committed history entry as `undo_history_json` reports it. The
/// `timestamp_ms` a standalone action carries is the undo manager's
/// monotonic milliseconds (elapsed since its clock origin), not a
/// wall-clock time, and transaction entries carry none at all — so the
/// panel shows index + recorded name only and never dresses the raw
/// monotonic value up as a clock time.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoHistoryEntryRow {
    index: i64,
    name: String,
    timestamp_ms: Option<u64>,
}

/// The parsed history listing: chronological entries (applied steps,
/// then redoable future steps in replay order) plus the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoHistoryView {
    entries: Vec<UndoHistoryEntryRow>,
    current_index: i64,
    undo_depth: u32,
    redo_depth: u32,
    transaction_active: bool,
}

/// Parses `HirariCore::undo_history_json`. `None` is the engine-
/// unavailable response, kept distinct from an empty (but readable)
/// history.
fn parse_undo_history(json: &str) -> Option<UndoHistoryView> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("ok")?.as_bool()? != true {
        return None;
    }
    let entries = value
        .get("entries")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            Some(UndoHistoryEntryRow {
                index: entry.get("index")?.as_i64()?,
                name: entry
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                timestamp_ms: entry
                    .get("timestamp_ms")
                    .and_then(serde_json::Value::as_u64),
            })
        })
        .collect();
    Some(UndoHistoryView {
        entries,
        current_index: value
            .get("current_index")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(-1),
        undo_depth: value
            .get("undo_depth")
            .and_then(serde_json::Value::as_u64)
            .and_then(|depth| u32::try_from(depth).ok())
            .unwrap_or(0),
        redo_depth: value
            .get("redo_depth")
            .and_then(serde_json::Value::as_u64)
            .and_then(|depth| u32::try_from(depth).ok())
            .unwrap_or(0),
        transaction_active: value
            .get("transaction_active")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    })
}

/// Signed steps from `current_index` to `target_index` (negative: undo
/// that many times; positive: redo), clamped to the depths the stacks
/// actually hold so a stale painted target can never overrun either
/// stack. Pure, so the jump arithmetic is testable without an engine.
fn undo_jump_delta(current_index: i64, target_index: i64, undo_depth: u32, redo_depth: u32) -> i64 {
    let delta = target_index.saturating_sub(current_index);
    if delta < 0 {
        delta.max(-(i64::from(undo_depth)))
    } else {
        delta.min(i64::from(redo_depth))
    }
}

/// Whether a bridge diagnostic response (`{"ok":true,...}`) accepted
/// the call. Mirrors the synth card's helper for the diagnostic twins
/// used by the jump loop below.
fn diagnostic_ok(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

/// Jumps the history cursor to `target_index` by looping the checked
/// undo/redo diagnostics — each individual step is one public
/// `undo_diagnostic_json`/`redo_diagnostic_json` call, so the jump
/// itself records no history entries (replay only ever moves entries
/// between the stacks) and the first refused step stops the jump with
/// the steps already taken left in place. Returns the landed entry's
/// recorded name on success (empty when the entry was recorded
/// nameless, and also for a no-op jump onto the current entry).
fn jump_to_history_index(core: &HirariCore, target_index: i64) -> Result<String, String> {
    let history = parse_undo_history(&core.undo_history_json())
        .ok_or_else(|| "undo history unavailable".to_owned())?;
    if history.transaction_active {
        return Err("finish the current edit before jumping through history".to_owned());
    }
    let delta = undo_jump_delta(
        history.current_index,
        target_index,
        history.undo_depth,
        history.redo_depth,
    );
    let intended_index = history.current_index.saturating_add(delta);
    let steps = delta.unsigned_abs();
    for step in 0..steps {
        let response = if delta < 0 {
            core.undo_diagnostic_json()
        } else {
            core.redo_diagnostic_json()
        };
        if !diagnostic_ok(&response) {
            return Err(format!("jump step {} of {steps} was refused", step + 1));
        }
    }
    let landed = parse_undo_history(&core.undo_history_json())
        .ok_or_else(|| "undo history unavailable after jump".to_owned())?;
    if landed.current_index != intended_index {
        return Err("jump did not land on the selected step".to_owned());
    }
    Ok(landed
        .entries
        .iter()
        .find(|entry| entry.index == intended_index)
        .map(|entry| entry.name.clone())
        .unwrap_or_default())
}

/// Entry slots the panel always paints, whether or not that many
/// entries exist yet. The count is deliberately fixed: this card
/// mirrors the undo stacks, so a newly recorded edit would otherwise
/// *insert* layout nodes when the panel repaints after some unrelated
/// action — and a mid-rebuild insertion is exactly what the retained
/// layout (and the test harness driving it) cannot absorb, as the
/// dynamic-row cards' tests document. With a fixed slot count a new
/// entry only changes slot contents, never the node census.
const HISTORY_VISIBLE_ROWS: usize = 16;

/// Fixed slot-row height, identical for entry and pad slots (see the
/// slot-count note on [`HISTORY_VISIBLE_ROWS`]).
const HISTORY_ROW_HEIGHT: u32 = 28;

/// The window of entries the fixed slots show: everything when the
/// history fits, otherwise the `HISTORY_VISIBLE_ROWS` entries anchored
/// around the cursor (clamped to both ends, so the current entry is
/// always visible). Returns `(first_entry_position, window)`.
fn history_visible_window(
    entries: &[UndoHistoryEntryRow],
    current_index: i64,
) -> (usize, &[UndoHistoryEntryRow]) {
    if entries.len() <= HISTORY_VISIBLE_ROWS {
        return (0, entries);
    }
    let cursor = usize::try_from(current_index).unwrap_or(0);
    let start = cursor
        .saturating_sub(HISTORY_VISIBLE_ROWS / 2)
        .min(entries.len() - HISTORY_VISIBLE_ROWS);
    (start, &entries[start..start + HISTORY_VISIBLE_ROWS])
}

impl HirariAmeApp {
    pub(crate) fn history_card_view(&self) -> View {
        // UNDO HISTORY card (PROJECT page): the committed history read
        // live from the core at paint — the same re-read-at-paint
        // pattern as the MIDI-learn bindings, so no mirrored app state
        // (and no poll cell in `mod.rs`) is needed. The current entry
        // is primary, earlier steps secondary, and redoable future
        // steps (listed after the cursor) ghosted; clicking any other
        // entry jumps the cursor to it in the handler via
        // `jump_to_history_index`. Exactly `HISTORY_VISIBLE_ROWS` slots
        // paint every time (see the constant), so recording a new edit
        // never inserts layout nodes into the retained tree.
        let history = self
            .core
            .as_ref()
            .and_then(|core| parse_undo_history(&core.undo_history_json()));
        let mut rows: Vec<View> = Vec::new();
        let entry_count = history.as_ref().map_or(0, |history| history.entries.len());
        rows.push(View::HStack(vec![
            icon("undo"),
            View::Text(format!("UNDO HISTORY · {entry_count}")),
        ]));
        let (visible_start, visible) = match &history {
            Some(history) => history_visible_window(&history.entries, history.current_index),
            None => (0, &[][..]),
        };
        for slot in 0..HISTORY_VISIBLE_ROWS {
            match visible.get(slot) {
                Some(entry) => {
                    // `history` is `Some` whenever a window entry exists.
                    let history = history.as_ref().expect("visible entry implies history");
                    let is_current = entry.index == history.current_index;
                    let is_future = entry.index > history.current_index;
                    let display_name = if entry.name.trim().is_empty() {
                        "(unnamed step)".to_owned()
                    } else {
                        entry.name.clone()
                    };
                    let label = format!("#{} {display_name}", entry.index);
                    let jump_core = self.core.clone();
                    let jump_status = self.status.clone();
                    let jump_feedback = self.transport_feedback.clone();
                    let target_index = entry.index;
                    let jump_button = ButtonView::new(label.clone())
                        .action_id(format!("history.jump.{target_index}"))
                        .tooltip(format!("Jump history cursor to {label}"))
                        .disabled(history.transaction_active)
                        .on_press(move |_| {
                            let Some(core) = &jump_core else { return };
                            match jump_to_history_index(core, target_index) {
                                Ok(name) => {
                                    let name = name.trim();
                                    jump_status.set(if name.is_empty() {
                                        "UNDO HISTORY".to_owned()
                                    } else {
                                        format!("UNDO HISTORY · {name}")
                                    });
                                }
                                Err(_) => {
                                    let report = jump_feedback.clone();
                                    engine_checked(false, "Undo history jump", move |msg| {
                                        report.set(Some(msg))
                                    });
                                }
                            }
                        });
                    let jump_button: View = if is_current {
                        jump_button.primary().into()
                    } else if is_future {
                        jump_button.ghost().into()
                    } else {
                        jump_button.secondary().into()
                    };
                    let tag = if is_current {
                        "CURRENT"
                    } else if is_future {
                        "REDO"
                    } else {
                        ""
                    };
                    rows.push(
                        View::HStack(vec![jump_button, View::Caption(tag.to_owned())])
                            .frame(None, Some(HISTORY_ROW_HEIGHT)),
                    );
                }
                None => {
                    // Same node kinds and same height as an entry slot:
                    // a pad becoming an entry must change only contents,
                    // never the retained layout's shape or measure.
                    rows.push(
                        View::HStack(vec![
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty history slot"),
                            View::Caption(String::new()),
                        ])
                        .frame(None, Some(HISTORY_ROW_HEIGHT)),
                    );
                }
            }
        }
        let footer = match &history {
            None => "Undo history unavailable — engine not ready.".to_owned(),
            Some(history) if history.entries.is_empty() => {
                "No undo history yet — edits will appear here.".to_owned()
            }
            Some(history) => {
                let mut footer = if history.entries.len() > HISTORY_VISIBLE_ROWS {
                    format!(
                        "Steps #{}–#{} of {} (window around the current step)",
                        visible_start,
                        visible_start + visible.len() - 1,
                        history.entries.len()
                    )
                } else {
                    format!("{} steps", history.entries.len())
                };
                if history.transaction_active {
                    footer.push_str(" · Finish the current edit before jumping.");
                }
                footer
            }
        };
        rows.push(View::Caption(footer));
        View::Card(vec![View::VStack(rows)])
    }
}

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
        let (start, window) = history_visible_window(&entries, 20);
        assert_eq!(window.len(), HISTORY_VISIBLE_ROWS);
        assert_eq!(start, 12);
        assert!(window.iter().any(|entry| entry.index == 20));
        // Cursor at the end clamps to the last full window.
        let (start, window) = history_visible_window(&entries, 29);
        assert_eq!(start, 30 - HISTORY_VISIBLE_ROWS);
        assert_eq!(window.last().expect("window").index, 29);
        // Nothing applied yet (cursor -1): the first window.
        let (start, window) = history_visible_window(&entries, -1);
        assert_eq!(start, 0);
        assert_eq!(window.len(), HISTORY_VISIBLE_ROWS);
        // Short histories show whole.
        let (start, window) = history_visible_window(&entries[..3], 1);
        assert_eq!(start, 0);
        assert_eq!(window.len(), 3);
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
}
