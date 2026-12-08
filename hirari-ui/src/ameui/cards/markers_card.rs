//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn markers_card_view(&self) -> View {
        // MARKERS card (global tracks parity): add marker at playhead,
        // list beat/label/delete for each persisted marker.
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
        let add_marker_button = ButtonView::new("ADD MARKER")
            // The ButtonView wrapper swaps conventional labels for icon-only
            // content ("marker" matched the ADD MARKER label), which is why
            // this button showed only a flag glyph. Override the content
            // with the centered label text, as the clip inspector tabs do.
            .content(ame_kit::button_glyph(View::Text("ADD MARKER".to_owned())))
            .action_id("markers.add")
            .secondary()
            .on_press(move |_| {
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
        let add_range_button = ButtonView::new("ADD RANGE")
            .content(ame_kit::button_glyph(View::Text("ADD RANGE".to_owned())))
            .action_id("markers.add_range")
            .secondary()
            .on_press(move |_| {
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
        ]));
        for marker in sorted_for_card {
            let id = marker.id;
            let label = marker.label.clone();
            let beat = marker.beat;
            let end_beat = marker.end_beat;
            let delete_core = self.core.clone();
            let delete_refresh = self.markers.clone();
            let delete_feedback = self.transport_feedback.clone();
            let delete_button = ButtonView::new("DEL")
                .action_id(format!("markers.delete.{id}"))
                .secondary()
                .on_press(move |_| {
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
            let mut row_views: Vec<View> = vec![
                View::Caption(beat_caption),
                View::Caption(label),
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
}
