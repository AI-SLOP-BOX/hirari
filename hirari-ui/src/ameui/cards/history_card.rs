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
/// entry only changes slot contents, never the node census. The slots
/// paint one window of entries at a time (see
/// [`history_visible_window`]): by default the window follows the
/// cursor, and the PREVIOUS STEPS / NEXT STEPS buttons page it away
/// from the cursor instead of leaving far-off steps reachable only by
/// jumping the cursor step by step.
const HISTORY_VISIBLE_ROWS: usize = 16;

/// Fixed slot-row height, identical for entry and pad slots (see the
/// slot-count note on [`HISTORY_VISIBLE_ROWS`]).
const HISTORY_ROW_HEIGHT: u32 = 36;

/// Page start for the NEXT STEPS button: one slot window after the
/// currently painted start, or `None` when the painted window already
/// reaches the last entry (the button stays disabled then).
fn history_next_page_start(page_start: usize, total: usize) -> Option<usize> {
    let next = page_start + HISTORY_VISIBLE_ROWS;
    (next < total).then_some(next)
}

/// Page start for the PREVIOUS STEPS button: one slot window before
/// the currently painted start (saturating at the first entry, since
/// the follow window's start need not be page-aligned), or `None`
/// when the painted window already starts at the first entry.
fn history_previous_page_start(page_start: usize) -> Option<usize> {
    (page_start > 0).then(|| page_start.saturating_sub(HISTORY_VISIBLE_ROWS))
}

// Manually paged window: the cursor the page was taken at plus the
// first entry position it paints. Like the pool card's page starts,
// this card has no app-owned state slot for it, so it lives in a
// thread-local side table and survives view rebuilds. The pair is
// only honoured while the cursor still equals the recorded one (see
// [`history_visible_window`]), so any cursor move — a jump from this
// card, or an undo/redo elsewhere — returns the panel to following
// the cursor without any handler here having to notice.
thread_local! {
    static HISTORY_PAGE_STATE: std::cell::RefCell<(Option<i64>, Option<usize>)> =
        std::cell::RefCell::new((None, None));
}

fn history_page_state() -> (Option<i64>, Option<usize>) {
    HISTORY_PAGE_STATE.with(|state| *state.borrow())
}

fn set_history_page_start(cursor: i64, page_start: usize) {
    HISTORY_PAGE_STATE.with(|state| {
        *state.borrow_mut() = (Some(cursor), Some(page_start));
    });
}

/// The window of entries the fixed slots show: everything when the
/// history fits, otherwise `HISTORY_VISIBLE_ROWS` entries. With no
/// manual page (or after the cursor has moved since one was taken)
/// the window anchors around the cursor, clamped to both ends so the
/// current entry is always visible; a manual page recorded at the
/// still-current cursor paints from its recorded start instead,
/// clamped to the last full window so a stale start (steps undone
/// and replaced since) can never point past the end. Returns
/// `(first_entry_position, window)`.
fn history_visible_window(
    entries: &[UndoHistoryEntryRow],
    current_index: i64,
    page_cursor: Option<i64>,
    page_start: Option<usize>,
) -> (usize, &[UndoHistoryEntryRow]) {
    if entries.len() <= HISTORY_VISIBLE_ROWS {
        return (0, entries);
    }
    let cursor = usize::try_from(current_index).unwrap_or(0);
    let anchored = cursor
        .saturating_sub(HISTORY_VISIBLE_ROWS / 2)
        .min(entries.len() - HISTORY_VISIBLE_ROWS);
    let start = match page_start {
        Some(requested) if page_cursor == Some(current_index) => {
            requested.min(entries.len() - HISTORY_VISIBLE_ROWS)
        }
        _ => anchored,
    };
    (start, &entries[start..start + HISTORY_VISIBLE_ROWS])
}

impl HirariAmeApp {
    /// Undo History overlay (Edit menu / Ctrl+Alt+H): the live history
    /// card in a centered frosted modal that closes on Dismiss, Esc or a
    /// backdrop click. Jump buttons keep their existing on_press path so
    /// the cursor moves while the overlay stays open for stepping.
    pub(in crate::ameui) fn with_undo_history_overlay(&self, base: View) -> View {
        if !self.show_undo_history_overlay.get() {
            return base;
        }
        let history = self
            .core
            .as_ref()
            .and_then(|core| parse_undo_history(&core.undo_history_json()));
        let mut rows: Vec<View> = Vec::new();
        const OVERLAY_ROWS: usize = 10;
        match &history {
            None => rows.push(View::Caption(
                "Undo history unavailable — engine not ready.".to_owned(),
            )),
            Some(history) if history.entries.is_empty() => rows.push(View::Caption(
                "No undo history yet — edits will appear here.".to_owned(),
            )),
            Some(history) => {
                let cursor = usize::try_from(history.current_index).unwrap_or(0);
                let start = cursor
                    .saturating_sub(OVERLAY_ROWS / 2)
                    .min(history.entries.len().saturating_sub(OVERLAY_ROWS));
                let end = (start + OVERLAY_ROWS).min(history.entries.len());
                for entry in &history.entries[start..end] {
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
                        .action_id(format!("history.overlay.jump.{target_index}"))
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
                            .frame(None, Some(36)),
                    );
                }
            }
        }
        let footer_text = match &history {
            None => "Engine not ready.".to_owned(),
            Some(history) if history.entries.is_empty() => "No steps yet.".to_owned(),
            Some(history) => {
                let mut text = format!("{} steps", history.entries.len());
                if history.transaction_active {
                    text.push_str(" · Finish the current edit before jumping.");
                }
                text
            }
        };
        let close: View = ButtonView::new("Close")
            .content(View::Center(vec![View::Text("Close".to_owned())]).frame(Some(62), Some(22)))
            .action_id("history.overlay.dismiss")
            .secondary()
            .into();
        let dialog = crate::ameui::view::frosted_frame(
            vec![
                View::HStack(vec![
                    icons::sized_icon("undo", 18),
                    View::Text("Undo History".to_owned())
                        .font_size(16)
                        .weight(ame_ui::view::TextWeight::Bold),
                    View::Spacer,
                    View::Caption("ESC TO CLOSE".to_owned()),
                ]),
                View::VStack(rows),
                View::HStack(vec![View::Caption(footer_text), View::Spacer, close]),
            ],
            "#1B1728F5",
            "#5C517A",
            16.0,
            14,
            8,
            12,
        )
        .frame(Some(580), None);
        let dialog = View::Opacity {
            opacity: self.modal_fade.get(),
            animation: Some(ame_ui::view::AnimationSpec::new(
                140,
                ame_ui::view::Easing::EaseOutCubic,
            )),
            child: Box::new(dialog),
        };
        View::Overlay {
            base: Box::new(base),
            foreground: Box::new(View::Center(vec![dialog])),
            dismiss_action_id: Some("history.overlay.dismiss".to_owned()),
        }
    }

    /// Keyboard stepping inside the Undo History overlay: moves the
    /// history cursor by `delta` entries (negative = older/undo,
    /// positive = newer/redo), refreshes the arrangement mirror and
    /// reports the landed step. Clamps at the ends and reports there.
    pub(in crate::ameui) fn undo_history_step(&self, delta: i64) -> bool {
        let Some(core) = &self.core else { return false };
        let Some(history) = parse_undo_history(&core.undo_history_json()) else {
            self.set_transport_feedback("Undo history unavailable".to_owned());
            return false;
        };
        if history.transaction_active {
            self.set_transport_feedback(
                "Finish the current edit before jumping through history".to_owned(),
            );
            return false;
        }
        let current = history.current_index;
        let max_index = history
            .entries
            .iter()
            .map(|entry| entry.index)
            .max()
            .unwrap_or(current);
        let target = (current + delta).clamp(0, max_index);
        if target == current {
            self.status.set(
                if delta < 0 {
                    "OLDEST HISTORY STEP"
                } else {
                    "LATEST HISTORY STEP"
                }
                .to_owned(),
            );
            return true;
        }
        match jump_to_history_index(core, target) {
            Ok(name) => {
                self.refresh_arrange_state(core);
                let name = name.trim();
                self.status.set(if name.is_empty() {
                    "UNDO HISTORY".to_owned()
                } else {
                    format!("UNDO HISTORY · {name}")
                });
                true
            }
            Err(message) => {
                self.set_transport_feedback(message);
                false
            }
        }
    }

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
        let (page_cursor, page_start) = history_page_state();
        let (visible_start, visible) = match &history {
            Some(history) => history_visible_window(
                &history.entries,
                history.current_index,
                page_cursor,
                page_start,
            ),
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
                        "Steps #{}–#{} of {} (PREVIOUS/NEXT STEPS page through history)",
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

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: it never jumps the history cursor itself.
        let entry_total = history.as_ref().map_or(0, |history| history.entries.len());
        let page_tooltip = if entry_total == 0 {
            "No undo history yet".to_owned()
        } else {
            format!(
                "Showing steps {}–{} of {} (in recorded order)",
                visible_start + 1,
                visible_start + visible.len(),
                entry_total
            )
        };
        let page_cursor_index = history.as_ref().map_or(-1, |history| history.current_index);
        let previous_target = history_previous_page_start(visible_start);
        let previous_button = ButtonView::new("PREVIOUS STEPS")
            .small()
            .secondary()
            .action_id("history.previous_page")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_history_page_start(page_cursor_index, target);
                }
            });
        let next_target = history_next_page_start(visible_start, entry_total);
        let next_button = ButtonView::new("NEXT STEPS")
            .small()
            .secondary()
            .action_id("history.next_page")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_history_page_start(page_cursor_index, target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));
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
