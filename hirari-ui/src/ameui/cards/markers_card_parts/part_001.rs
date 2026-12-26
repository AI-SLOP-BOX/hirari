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
