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
                let _ = core.upsert_marker(next_id, &format!("Mark {next_id}"), beat, "#646496");
                add_marker_refresh.set(parse_markers(&core.markers_json()));
            });
        let mut marker_rows: Vec<View> = Vec::new();
        marker_rows.push(View::HStack(vec![
            icon("marker"),
            View::Text(format!("MARKERS · {}", sorted_for_card.len())),
        ]));
        // Fixed 120px width: as the sole child of this row's HStack the
        // button measured only 20px wide (its icon content), so the label
        // never fit. The delete/cycle row buttons below keep their natural
        // width.
        marker_rows.push(View::HStack(vec![
            View::from(add_marker_button).frame(Some(120), None)
        ]));
        for marker in sorted_for_card {
            let id = marker.id;
            let label = marker.label.clone();
            let beat = marker.beat;
            let end_beat = marker.end_beat;
            let delete_core = self.core.clone();
            let delete_refresh = self.markers.clone();
            let delete_button = ButtonView::new("DEL")
                .action_id(format!("markers.delete.{id}"))
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &delete_core else { return };
                    let _ = core.delete_marker(id);
                    delete_refresh.set(parse_markers(&core.markers_json()));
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
