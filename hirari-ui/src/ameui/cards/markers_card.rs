//! View cards for the AmeUI shell.
use crate::ameui::*;

thread_local! {
    /// In-progress marker label text keyed by (marker id, committed
    /// label it was typed against) — the clip inspector's track-name
    /// side table, mirrored so a row field (rebuilt on every poll)
    /// keeps typed text between the last keystroke and Enter/SET.
    /// Keying by the committed label discards the edit automatically
    /// whenever the committed label moves; a successful commit clears
    /// the entry.
    static MARKER_LABEL_TEXT: std::cell::RefCell<
        std::collections::HashMap<(u32, String), String>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The row field's current text: the in-progress edit typed against
/// `committed_label`, else the committed label itself.
fn marker_label_field_text(marker_id: u32, committed_label: &str) -> String {
    MARKER_LABEL_TEXT.with(|cell| {
        cell.borrow()
            .get(&(marker_id, committed_label.to_owned()))
            .cloned()
            .unwrap_or_else(|| committed_label.to_owned())
    })
}

fn set_marker_label_field_text(marker_id: u32, committed_label: &str, text: String) {
    MARKER_LABEL_TEXT.with(|cell| {
        cell.borrow_mut()
            .insert((marker_id, committed_label.to_owned()), text);
    });
}

fn clear_marker_label_field_text(marker_id: u32, committed_label: &str) {
    MARKER_LABEL_TEXT.with(|cell| {
        cell.borrow_mut()
            .remove(&(marker_id, committed_label.to_owned()));
    });
}

/// Palette used by the marker color cycler, starting at the default
/// indigo. Custom off-palette colors restart at the first entry.
pub(in crate::ameui) const MARKER_COLOR_PALETTE: [&str; 6] = [
    "#646496", "#e05a6d", "#e8a23a", "#4cc38a", "#4a9eff", "#b06cf0",
];

/// Formats a marker's RGB mirror as the `#rrggbb` string Core stores.
pub(in crate::ameui) fn marker_color_hex(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

/// Next palette color after `current`, wrapping around the palette and
/// starting from the default for off-palette colors.
pub(in crate::ameui) fn next_marker_color(current: &str) -> &'static str {
    let current = current.trim();
    match MARKER_COLOR_PALETTE
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(current))
    {
        Some(index) => MARKER_COLOR_PALETTE[(index + 1) % MARKER_COLOR_PALETTE.len()],
        None => MARKER_COLOR_PALETTE[0],
    }
}

/// Cycles one marker's color through the palette via a whole-struct
/// upsert (preserving label, beat and range) as one marker-history
/// entry. Refuses while the arrange is locked.
pub(in crate::ameui) fn cycle_marker_color_for_id(
    core: &Option<std::rc::Rc<HirariCore>>,
    markers: &State<Vec<ArrangeMarker>>,
    status: &State<String>,
    feedback: &State<Option<String>>,
    arrange_locked: bool,
    marker_id: u32,
) -> bool {
    if arrange_locked {
        feedback.set(Some("Arrange is locked".to_owned()));
        return false;
    }
    let Some(core) = core.as_ref() else {
        feedback.set(Some("Marker color FAILED".to_owned()));
        return false;
    };
    let Some(marker) = markers
        .get()
        .into_iter()
        .find(|marker| marker.id == marker_id)
    else {
        feedback.set(Some("Marker not found".to_owned()));
        return false;
    };
    let current = marker_color_hex(marker.color);
    let next = next_marker_color(&current);
    let report = feedback.clone();
    if !engine_checked(
        core.upsert_marker_with_end_beat(
            marker.id,
            &marker.label,
            marker.beat,
            next,
            marker.end_beat,
        ),
        "Marker color",
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    markers.set(parse_markers(&core.markers_json()));
    status.set(format!("MARKER COLOR {next} · {}", marker.label));
    true
}

/// Commits a marker rename from the row label field (the inspector
/// track-name pattern: Enter submits, the SET button applies the same
/// buffer). A locked arrange refuses first, like the canvas marker
/// drag. The label is trimmed; empty, overlong (>128 bytes) or
/// NUL-bearing labels are refused with feedback mirroring
/// `MarkerContract::validate`, and the mirror is left untouched. A
/// valid label goes through the core `rename_marker`, which applies
/// it to the stored row (beat, end and color preserved) as one
/// marker-history entry — one undo restores the previous label.
/// Duplicate labels are allowed (validation has no uniqueness rule).
/// The mirror refreshes only on success.
fn commit_marker_rename(
    core: &Option<std::rc::Rc<HirariCore>>,
    markers: &State<Vec<ArrangeMarker>>,
    feedback: &State<Option<String>>,
    marker_id: u32,
    raw_label: &str,
    arrange_locked: bool,
) -> bool {
    if arrange_locked {
        feedback.set(Some("Arrange is locked".to_owned()));
        return false;
    }
    let label = raw_label.trim();
    if label.is_empty() {
        feedback.set(Some("Marker label rejected: label is empty".to_owned()));
        return false;
    }
    if label.len() > 128 {
        feedback.set(Some(
            "Marker label rejected: label exceeds 128 bytes".to_owned(),
        ));
        return false;
    }
    if label.contains('\0') {
        feedback.set(Some(
            "Marker label rejected: label contains invalid characters".to_owned(),
        ));
        return false;
    }
    let Some(core) = core.as_ref() else {
        feedback.set(Some("Rename marker FAILED".to_owned()));
        return false;
    };
    let report = feedback.clone();
    if !engine_checked(
        core.rename_marker(marker_id, label),
        "Rename marker",
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    markers.set(parse_markers(&core.markers_json()));
    feedback.set(Some(format!("MARKER RENAMED: {label}")));
    true
}

impl HirariAmeApp {
    pub(crate) fn markers_card_view(&self) -> View {
        // MARKERS card (global tracks parity): add marker at playhead,
        // list beat/editable-label/delete for each persisted marker.
        let sorted_for_card = {
            let markers = self.markers.get();
            let mut sorted = markers.clone();
            sorted.sort_by(|a, b| {
                a.beat
                    .partial_cmp(&b.beat)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.id.cmp(&b.id))
            });
            sorted
        };
        let add_marker_core = self.core.clone();
        let add_marker_playhead = self.playhead_beats.clone();
        let add_marker_refresh = self.markers.clone();
        let add_marker_feedback = self.transport_feedback.clone();
        let add_marker_locked = self.arrange_locked.clone();
        let add_marker_button = ButtonView::new("ADD MARKER")
            // The ButtonView wrapper swaps conventional labels for icon-only
            // content ("marker" matched the ADD MARKER label), which is why
            // this button showed only a flag glyph. Override the content
            // with the centered label text, as the clip inspector tabs do.
            .content(ame_kit::button_glyph(View::Text("ADD MARKER".to_owned())))
            .action_id("markers.add")
            .secondary()
            .on_press(move |_| {
                // Locked arrange refuses, like the canvas marker drag.
                if add_marker_locked.get() {
                    add_marker_feedback.set(Some("Arrange is locked".to_owned()));
                    return;
                }
                let Some(core) = &add_marker_core else { return };
                let markers = add_marker_refresh.get();
                let next_id = markers.iter().map(|marker| marker.id).max().unwrap_or(0) + 1;
                let beat = add_marker_playhead.get();
                let report = add_marker_feedback.clone();
                if engine_checked(
                    core.upsert_marker(next_id, &format!("Mark {next_id}"), beat, "#646496"),
                    "Add marker",
                    move |msg| report.set(Some(msg)),
                ) {
                    add_marker_refresh.set(parse_markers(&core.markers_json()));
                }
            });
        let add_range_core = self.core.clone();
        let add_range_refresh = self.markers.clone();
        let add_range_feedback = self.transport_feedback.clone();
        let add_range_start = self.cycle_start_beats.clone();
        let add_range_end = self.cycle_end_beats.clone();
        let add_range_locked = self.arrange_locked.clone();
        let add_range_button = ButtonView::new("ADD RANGE")
            .content(ame_kit::button_glyph(View::Text("ADD RANGE".to_owned())))
            .action_id("markers.add_range")
            .secondary()
            .on_press(move |_| {
                if add_range_locked.get() {
                    add_range_feedback.set(Some("Arrange is locked".to_owned()));
                    return;
                }
                let Some(core) = &add_range_core else { return };
                let start = f64::from(add_range_start.get());
                let end = f64::from(add_range_end.get());
                // No cycle range set (end <= start, as after a fresh
                // project): do not invent a span the user never chose —
                // report the failure instead, mirroring the arrange
                // toolbar's "set a cycle range first" handling. With a
                // cycle set, the marker spans exactly that range so its
                // row gains the CYCLE button.
                if !start.is_finite() || !end.is_finite() || end <= start {
                    let report = add_range_feedback.clone();
                    let _ =
                        engine_checked(false, "Add marker range", move |msg| report.set(Some(msg)));
                    return;
                }
                let markers = add_range_refresh.get();
                let next_id = markers.iter().map(|marker| marker.id).max().unwrap_or(0) + 1;
                let report = add_range_feedback.clone();
                if engine_checked(
                    core.upsert_marker_with_end_beat(
                        next_id,
                        &format!("Mark {next_id}"),
                        start,
                        "#646496",
                        Some(end),
                    ),
                    "Add marker range",
                    move |msg| report.set(Some(msg)),
                ) {
                    add_range_refresh.set(parse_markers(&core.markers_json()));
                }
            });
        let clear_all_core = self.core.clone();
        let clear_all_markers = self.markers.clone();
        let clear_all_feedback = self.transport_feedback.clone();
        let clear_all_status = self.status.clone();
        let clear_all_locked = self.arrange_locked.clone();
        let clear_all_button = ButtonView::new("CLEAR ALL")
            .content(ame_kit::button_glyph(View::Text("CLEAR ALL".to_owned())))
            .action_id("markers.clear_all")
            .secondary()
            .on_press(move |_| {
                if clear_all_locked.get() {
                    clear_all_feedback.set(Some("Arrange is locked".to_owned()));
                    return;
                }
                let Some(core) = &clear_all_core else { return };
                if clear_all_markers.get().is_empty() {
                    clear_all_status.set("NO MARKERS TO CLEAR".to_owned());
                    return;
                }
                let removed = core.clear_markers();
                clear_all_markers.set(parse_markers(&core.markers_json()));
                clear_all_status.set(if removed > 0 {
                    format!("MARKERS CLEARED · {removed}")
                } else {
                    "NO MARKERS TO CLEAR".to_owned()
                });
            });
        let mut marker_rows: Vec<View> = Vec::new();
        marker_rows.push(View::HStack(vec![
            icon("marker"),
            View::Text(format!("MARKERS · {}", sorted_for_card.len())),
        ]));
        // Fixed 120px width per button: as the sole child of this row's
        // HStack the button measured only 20px wide (its icon content),
        // so the label never fit. The delete/cycle row buttons below
        // keep their natural width.
        marker_rows.push(View::HStack(vec![
            View::from(add_marker_button).frame(Some(120), None),
            View::from(add_range_button).frame(Some(120), None),
            View::from(clear_all_button).frame(Some(120), None),
        ]));
        for marker in sorted_for_card {
            let id = marker.id;
            let label = marker.label.clone();
            let beat = marker.beat;
            let end_beat = marker.end_beat;
            let delete_core = self.core.clone();
            let delete_refresh = self.markers.clone();
            let delete_feedback = self.transport_feedback.clone();
            let delete_locked = self.arrange_locked.clone();
            let delete_button = ButtonView::new("DEL")
                .action_id(format!("markers.delete.{id}"))
                .secondary()
                .on_press(move |_| {
                    if delete_locked.get() {
                        delete_feedback.set(Some("Arrange is locked".to_owned()));
                        return;
                    }
                    let Some(core) = &delete_core else { return };
                    let report = delete_feedback.clone();
                    if engine_checked(core.delete_marker(id), "Delete marker", move |msg| {
                        report.set(Some(msg))
                    }) {
                        delete_refresh.set(parse_markers(&core.markers_json()));
                    }
                });
            let beat_caption = match end_beat {
                Some(end_beat) => format!("BEAT {:.2} → {:.2}", beat, end_beat),
                None => format!("BEAT {:.2}", beat),
            };
            // Label field prefilled with the committed label and an
            // explicit SET button: both submit the same buffered text
            // through `commit_marker_rename`, mirroring the inspector
            // track-name field (Enter to apply). The placeholder names
            // the marker id so harness field lookups stay unambiguous
            // when several marker rows paint.
            let rename_core = self.core.clone();
            let rename_markers = self.markers.clone();
            let rename_feedback = self.transport_feedback.clone();
            let rename_id = id;
            let rename_committed = label.clone();
            let rename_initial = marker_label_field_text(rename_id, &rename_committed);
            let change_id = id;
            let change_committed = rename_committed.clone();
            let submit_id = id;
            let submit_committed = rename_committed.clone();
            let submit_locked = self.arrange_locked.clone();
            let label_field = TextFieldView::new(
                rename_initial,
                format!("marker {id} label (Enter to apply)"),
            )
            .change_action_id(format!("markers.rename.{id}"))
            .submit_action_id(format!("markers.rename.{id}"))
            .disabled(self.core.is_none())
            .on_change(move |value| {
                set_marker_label_field_text(change_id, &change_committed, value)
            })
            .on_submit(move || {
                let text = marker_label_field_text(submit_id, &submit_committed);
                if commit_marker_rename(
                    &rename_core,
                    &rename_markers,
                    &rename_feedback,
                    submit_id,
                    &text,
                    submit_locked.get(),
                ) {
                    clear_marker_label_field_text(submit_id, &submit_committed);
                }
            });
            let apply_core = self.core.clone();
            let apply_markers = self.markers.clone();
            let apply_feedback = self.transport_feedback.clone();
            let apply_id = id;
            let apply_committed = rename_committed;
            let apply_locked = self.arrange_locked.clone();
            let rename_button = ButtonView::new("SET")
                .action_id(format!("markers.rename.{id}"))
                .tooltip("Apply this marker label (Enter in the label field applies too)")
                .secondary()
                .on_press(move |_| {
                    let text = marker_label_field_text(apply_id, &apply_committed);
                    if commit_marker_rename(
                        &apply_core,
                        &apply_markers,
                        &apply_feedback,
                        apply_id,
                        &text,
                        apply_locked.get(),
                    ) {
                        clear_marker_label_field_text(apply_id, &apply_committed);
                    }
                });
            let color_core = self.core.clone();
            let color_markers = self.markers.clone();
            let color_status = self.status.clone();
            let color_feedback = self.transport_feedback.clone();
            let color_locked = self.arrange_locked.clone();
            let color_id = id;
            let color_button = ButtonView::new("COL")
                .action_id(format!("markers.color.{id}"))
                .tooltip("Cycle this marker's color")
                .secondary()
                .on_press(move |_| {
                    let _ = cycle_marker_color_for_id(
                        &color_core,
                        &color_markers,
                        &color_status,
                        &color_feedback,
                        color_locked.get(),
                        color_id,
                    );
                });
            let mut row_views: Vec<View> = vec![
                View::Caption(beat_caption),
                View::from(label_field).frame(Some(150), Some(36)),
                rename_button.into(),
                color_button.into(),
                View::Spacer,
            ];
            if end_beat.is_some() {
                let cycle_core = self.core.clone();
                let cycle_status = self.status.clone();
                let cycle_button = ButtonView::new("CYCLE")
                    .action_id(format!("markers.cycle.{id}"))
                    .secondary()
                    .on_press(move |_| {
                        let Some(core) = &cycle_core else {
                            cycle_status.set("MARKER CYCLE FAILED: ENGINE UNAVAILABLE".to_owned());
                            return;
                        };
                        let applied = core.set_cycle_from_marker(id);
                        cycle_status.set(if applied {
                            format!("MARKER CYCLE SET FROM MARKER {id}")
                        } else {
                            format!("MARKER CYCLE FAILED FOR MARKER {id}")
                        });
                    });
                row_views.push(cycle_button.into());
            }
            row_views.push(delete_button.into());
            marker_rows.push(View::HStack(row_views));
        }
        let markers_card = View::Card(vec![View::VStack(marker_rows)]);

        markers_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_button_cycles_marker_color_and_keeps_range() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                assert!(core.upsert_marker_with_end_beat(1, "Chorus", 8.0, "#646496", Some(12.0)));
                app.markers.set(parse_markers(&core.markers_json()));
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let color = harness
                    .find_button("COL")
                    .expect("marker row must paint its COL button");
                let _ = harness.click_button(color);
                let marker = harness
                    .app()
                    .markers
                    .get()
                    .into_iter()
                    .find(|marker| marker.id == 1)
                    .expect("marker must remain");
                assert_eq!(marker.color, [0xe0, 0x5a, 0x6d]);
                assert_eq!(marker.end_beat, Some(12.0));
                assert_eq!(harness.app().status.get(), "MARKER COLOR #e05a6d · Chorus");
                let stored: Vec<hirari_core_bridge::project_contracts::MarkerContract> =
                    serde_json::from_str(&core.markers_json()).unwrap_or_default();
                let stored = stored
                    .iter()
                    .find(|marker| marker.id == 1)
                    .expect("core marker must remain");
                assert_eq!(stored.color, "#e05a6d");
                assert_eq!(stored.end_beat, Some(12.0));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn clear_all_button_removes_every_marker_and_undo_restores_them() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                assert!(core.upsert_marker(1, "Verse", 4.0, "#646496"));
                assert!(core.upsert_marker(2, "Chorus", 8.0, "#646496"));
                app.markers.set(parse_markers(&core.markers_json()));
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let clear = harness
                    .find_button("CLEAR ALL")
                    .expect("marker card must paint its CLEAR ALL button");
                let _ = harness.click_button(clear);
                assert!(harness.app().markers.get().is_empty());
                assert!(parse_markers(&core.markers_json()).is_empty());
                assert_eq!(harness.app().status.get(), "MARKERS CLEARED · 2");
                core.undo();
                harness
                    .app_mut()
                    .markers
                    .set(parse_markers(&core.markers_json()));
                assert_eq!(harness.app().markers.get().len(), 2);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_marker_refusals_leave_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                // Preset before harness creation: a negative playhead
                // makes ADD MARKER refuse, and a zero cycle range counts
                // as unset for ADD RANGE.
                app.playhead_beats.set(-1.0);
                app.cycle_start_beats.set(0.0);
                app.cycle_end_beats.set(0.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    !core.upsert_marker(999_999, "probe", -1.0, "#646496"),
                    "probe: negative beat must refuse"
                );
                let before = harness.app().markers.get().len();
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                assert!(harness.click_button(add_point).unwrap());
                assert_eq!(
                    harness.app().markers.get().len(),
                    before,
                    "refused ADD must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Add marker FAILED")
                );

                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                assert!(harness.click_button(add_range).unwrap());
                assert_eq!(
                    harness.app().markers.get().len(),
                    before,
                    "unset cycle range must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Add marker range FAILED")
                );
                assert!(
                    harness.find_button("CYCLE").is_none(),
                    "no ranged marker, so no CYCLE button"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_range_creates_ranged_marker_with_cycle_button() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                // Preset before harness creation: the cycle range the
                // ranged marker must span.
                let start_sample = core.beats_to_samples(4.0);
                let end_sample = core.beats_to_samples(12.0);
                assert!(core.set_cycle_range(start_sample, end_sample, true));
                app.cycle_start_beats.set(4.0);
                app.cycle_end_beats.set(12.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();

                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                // The click dispatches (the closure runs) and the harness
                // then errors rebuilding the retained layout with the new
                // marker row inserted; assert the engine-side result
                // instead (same pattern as the add-track footer tests).
                let _ = harness.click_button(add_range);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let mirrored = harness.app().markers.get();
                assert!(
                    mirrored
                        .iter()
                        .any(|marker| marker.beat == 4.0 && marker.end_beat == Some(12.0)),
                    "mirror must carry the ranged marker, got {mirrored:?}"
                );
                let stored = parse_markers(&core.markers_json());
                assert!(
                    stored
                        .iter()
                        .any(|marker| marker.beat == 4.0 && marker.end_beat == Some(12.0)),
                    "core must carry the ranged marker, got {stored:?}"
                );
                let _ = harness.refresh();
                assert!(
                    harness.find_button("CYCLE").is_some(),
                    "ranged marker row must gain the CYCLE button"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn add_marker_point_creation_is_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                for _ in 0..12 {
                    app.poll_engine();
                }
                app.playhead_beats.set(2.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                // Dispatch runs the closure; the harness rebuild then
                // errors on the retained layout with the new row inserted
                // (see the ranged-marker test), so assert the result.
                let _ = harness.click_button(add_point);
                assert_eq!(harness.app().transport_feedback.get(), None);
                let mirrored = harness.app().markers.get();
                assert!(
                    mirrored
                        .iter()
                        .any(|marker| marker.beat == 2.0 && marker.end_beat.is_none()),
                    "point marker must be created at the playhead, got {mirrored:?}"
                );
                let stored = parse_markers(&core.markers_json());
                assert!(
                    stored
                        .iter()
                        .any(|marker| marker.beat == 2.0 && marker.end_beat.is_none()),
                    "core must carry the point marker, got {stored:?}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn refused_delete_leaves_mirror_unchanged() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Doomed", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "poll must mirror the seeded marker"
                );
                // Remove it directly in the core so the row's delete has
                // nothing to delete; the mirror must keep the row.
                assert!(core.delete_marker(777));
                let delete = harness
                    .find_button_by_action("markers.delete.777")
                    .expect("delete button must paint on the seeded row");
                assert!(harness.click_button(delete).unwrap());
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "refused delete must not move the mirror"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Delete marker FAILED")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn locked_arrange_refuses_marker_add_range_and_delete() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Seed", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                // A valid cycle range and playhead, so only the lock
                // can refuse the adds below.
                let start_sample = core.beats_to_samples(4.0);
                let end_sample = core.beats_to_samples(12.0);
                assert!(core.set_cycle_range(start_sample, end_sample, true));
                app.cycle_start_beats.set(4.0);
                app.cycle_end_beats.set(12.0);
                app.playhead_beats.set(2.0);
                app.arrange_locked.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let before = core.markers_json();
                let mirror_before = harness.app().markers.get().len();
                assert!(
                    harness
                        .app()
                        .markers
                        .get()
                        .iter()
                        .any(|marker| marker.id == 777),
                    "poll must mirror the seeded marker"
                );

                harness.app().transport_feedback.set(None);
                let add_point = harness
                    .find_button("ADD MARKER")
                    .expect("ADD MARKER button must paint");
                assert!(harness.click_button(add_point).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);

                harness.app().transport_feedback.set(None);
                let add_range = harness
                    .find_button("ADD RANGE")
                    .expect("ADD RANGE button must paint beside ADD MARKER");
                assert!(harness.click_button(add_range).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);

                harness.app().transport_feedback.set(None);
                let delete = harness
                    .find_button_by_action("markers.delete.777")
                    .expect("delete button must paint on the seeded row");
                assert!(harness.click_button(delete).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.markers_json(), before);
                assert_eq!(harness.app().markers.get().len(), mirror_before);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn rename_helper_refuses_invalid_and_commits_valid_labels() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.upsert_marker_with_end_beat(777, "Original", 8.0, "#123456", Some(16.0)));
        assert!(core.upsert_marker(778, "Neighbour", 20.0, "#abcdef"));
        app.markers.set(parse_markers(&core.markers_json()));
        let before = core.markers_json();
        let mirror_label = |id: u32| {
            app.markers
                .get()
                .iter()
                .find(|marker| marker.id == id)
                .map(|marker| marker.label.clone())
                .expect("seeded marker in mirror")
        };

        // Whitespace-only: refused with feedback, core and mirror
        // both keep the committed label.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "   ",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label is empty")
        );
        assert_eq!(core.markers_json(), before);
        assert_eq!(mirror_label(777), "Original");

        // Overlong and NUL-bearing labels refuse the same way
        // (mirroring `MarkerContract::validate`).
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            &"x".repeat(129),
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label exceeds 128 bytes")
        );
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "Bad\0Name",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Marker label rejected: label contains invalid characters")
        );
        assert_eq!(core.markers_json(), before);

        // Unknown id and missing core refuse through the checked path.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            999,
            "Valid",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Rename marker FAILED")
        );
        let no_core: Option<std::rc::Rc<HirariCore>> = None;
        assert!(!commit_marker_rename(
            &no_core,
            &app.markers,
            &app.transport_feedback,
            777,
            "Valid",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Rename marker FAILED")
        );
        assert_eq!(core.markers_json(), before);

        // Locked arrange refuses a valid label the same way, before
        // any validation or core call.
        assert!(!commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "LockedOut",
            true,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(core.markers_json(), before);
        assert_eq!(mirror_label(777), "Original");

        // Valid label: trimmed, committed to the stored row with
        // beat/end/color preserved, and mirrored.
        assert!(commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            777,
            "  Chorus  ",
            false,
        ));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("MARKER RENAMED: Chorus")
        );
        assert_eq!(mirror_label(777), "Chorus");
        assert!(
            core.markers_json().contains("\"#123456\""),
            "stored color must survive the rename: {}",
            core.markers_json()
        );
        let stored = parse_markers(&core.markers_json())
            .into_iter()
            .find(|marker| marker.id == 777)
            .expect("renamed marker in core");
        assert_eq!(stored.label, "Chorus");
        assert_eq!(stored.beat, 8.0);
        assert_eq!(stored.end_beat, Some(16.0));
        assert_eq!(stored.color, [0x12, 0x34, 0x56]);

        // Duplicate labels are allowed: validation has no uniqueness
        // rule (the template starter seeds two "Chorus" markers).
        assert!(commit_marker_rename(
            &app.core,
            &app.markers,
            &app.transport_feedback,
            778,
            "Chorus",
            false,
        ));
        assert_eq!(mirror_label(777), "Chorus");
        assert_eq!(mirror_label(778), "Chorus");
    }

    #[test]
    fn marker_label_field_paints_and_enter_renames() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker_with_end_beat(
                    777,
                    "Original",
                    8.0,
                    "#123456",
                    Some(16.0)
                ));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(
                    harness
                        .find_text_field("marker 777 label (Enter to apply)")
                        .is_some(),
                    "marker label field must paint on the seeded row"
                );
                assert!(harness
                    .type_text_in_field("marker 777 label (Enter to apply)", "X")
                    .unwrap());
                harness.press_enter().unwrap();
                let renamed = harness
                    .app()
                    .markers
                    .get()
                    .iter()
                    .find(|marker| marker.id == 777)
                    .map(|marker| marker.label.clone())
                    .expect("seeded marker still in mirror");
                assert_ne!(renamed, "Original");
                assert!(
                    renamed.contains('X'),
                    "typed text reached the field: {renamed}"
                );
                let stored = parse_markers(&core.markers_json())
                    .into_iter()
                    .find(|marker| marker.id == 777)
                    .expect("renamed marker in core");
                assert_eq!(stored.label, renamed);
                assert_eq!(stored.beat, 8.0);
                assert_eq!(stored.end_beat, Some(16.0));
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some(format!("MARKER RENAMED: {renamed}").as_str())
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn marker_set_button_applies_label_field_text() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                app.workspace_screen.set("PROJECT".to_owned());
                app.show_genesis.set(false);
                assert!(core.upsert_marker(777, "Original", 8.0, "#646496"));
                for _ in 0..12 {
                    app.poll_engine();
                }
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                assert!(harness
                    .type_text_in_field("marker 777 label (Enter to apply)", "Q")
                    .unwrap());
                let set_button = harness
                    .find_button_by_action("markers.rename.777")
                    .expect("SET button must paint on the seeded row");
                assert!(harness.click_button(set_button).unwrap());
                let renamed = harness
                    .app()
                    .markers
                    .get()
                    .iter()
                    .find(|marker| marker.id == 777)
                    .map(|marker| marker.label.clone())
                    .expect("seeded marker still in mirror");
                assert_ne!(renamed, "Original");
                assert!(
                    renamed.contains('Q'),
                    "typed text reached the field: {renamed}"
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some(format!("MARKER RENAMED: {renamed}").as_str())
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
