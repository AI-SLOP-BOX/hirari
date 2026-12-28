impl HirariAmeApp {
    /// Compact MIDI event list (Cubase-style List Editor lite) for the
    /// MIDI TOOLS accordion: shows the track's notes in timeline order
    /// with beat, pitch name, velocity, length and mute marker; pressing
    /// a row selects that note in the piano roll.
    pub(in crate::ameui) fn piano_event_list_section(&self) -> Vec<View> {
        const PITCH_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        const LIMIT: usize = 24;
        let notes = self.piano_notes.get();
        let track_id = self.piano_track.get();
        let mut indexes: Vec<usize> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.track_id == track_id)
            .map(|(index, _)| index)
            .collect();
        if indexes.is_empty() {
            return vec![View::Caption("NO NOTES ON THIS TRACK".to_owned())];
        }
        indexes.sort_by(|&a, &b| {
            notes[a]
                .start_beat
                .total_cmp(&notes[b].start_beat)
                .then(notes[a].pitch.cmp(&notes[b].pitch))
        });
        let total = indexes.len();
        let mut views: Vec<View> = vec![View::Caption(format!("{total} NOTES ON THIS TRACK"))];
        for index in indexes.into_iter().take(LIMIT) {
            let note = &notes[index];
            let octave = i16::from(note.pitch) / 12 - 1;
            let name = format!("{}{}", PITCH_NAMES[(note.pitch % 12) as usize], octave);
            let muted = if note.muted { "  M" } else { "" };
            let label = format!(
                "{:.2}  {}  v{}  {:.2}b{}",
                note.start_beat, name, note.velocity, note.length_beats, muted
            );
            let selected_state = self.selected_note.clone();
            let multi_state = self.selected_notes.clone();
            let status = self.status.clone();
            let start = note.start_beat;
            let pitch_name = name.clone();
            views.push(
                ButtonView::new(label.clone())
                    .content(View::Text(label).font_size(10))
                    .action_id(format!("piano.list.select.{index}"))
                    .secondary()
                    .tooltip("Select this note in the piano roll")
                    .on_press(move |_| {
                        selected_state.set(Some(index));
                        multi_state.set(Vec::new());
                        status.set(format!("LIST: NOTE {pitch_name} @ {start:.2} SELECTED"));
                    })
                    .into(),
            );
        }
        if total > LIMIT {
            views.push(View::Caption(format!("SHOWING {LIMIT} OF {total} NOTES")));
        }
        views
    }
}
