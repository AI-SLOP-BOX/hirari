// FIT button for the piano window header: frames the selected
// notes (or every note on the edited track) inside the smallest
// selectable window span.

impl HirariAmeApp {
    pub(in crate::ameui) fn piano_window_fit_button(&self) -> ame_ui::view::ButtonView {
        use crate::ameui::shell::draw_piano::piano_view_fit_range;
        // FIT frames the edited notes (or the whole track when the
        // selection is empty) so long takes stay reachable without
        // stepping the zoom cycler note by note.
        let fit_notes = self.piano_notes.clone();
        let fit_selected = self.selected_note.clone();
        let fit_multi = self.selected_notes.clone();
        let fit_track = self.piano_track.clone();
        let fit_status = self.status.clone();
        let fit_button = ButtonView::new("FIT")
            .small()
            .secondary()
            .content(View::Text("FIT".to_owned()).font_size(11))
            .tooltip(
                "Fit the piano window to the selected notes (or every note on this track)",
            )
            .action_id("piano.zoom_fit")
            .on_press(move |_| {
                let track_id = fit_track.get();
                let notes = fit_notes.get();
                let mut indexes = fit_multi.get();
                if let Some(primary) = fit_selected.get() {
                    if !indexes.contains(&primary) {
                        indexes.push(primary);
                    }
                }
                let mut range: Option<(f64, f64)> = None;
                let selected: Vec<&PianoNote> = indexes
                    .iter()
                    .filter_map(|index| notes.get(*index))
                    .filter(|note| note.track_id == track_id)
                    .collect();
                let selected_range = !selected.is_empty();
                let candidates: Vec<&PianoNote> = if selected_range {
                    selected
                } else {
                    notes
                        .iter()
                        .filter(|note| note.track_id == track_id)
                        .collect()
                };
                for note in candidates {
                    let note_start = f64::from(note.start_beat.max(0.0));
                    let note_end = note_start + f64::from(note.length_beats.max(0.05));
                    range = Some(match range {
                        Some((low, high)) => (low.min(note_start), high.max(note_end)),
                        None => (note_start, note_end),
                    });
                }
                match range.and_then(|(start, end)| piano_view_fit_range(start, end).map(|fit| (start, end, fit))) {
                    Some((start, end, (window_start, span))) => fit_status.set(format!(
                        "PIANO FIT {start:.1}-{end:.1} · WINDOW {span:.0} BEATS FROM {window_start:.0}"
                    )),
                    None => fit_status.set("PIANO FIT: NO NOTES ON THIS TRACK".to_owned()),
                }
            });
        fit_button
    }
}
