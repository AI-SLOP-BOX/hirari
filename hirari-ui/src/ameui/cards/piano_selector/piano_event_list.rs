impl HirariAmeApp {
    /// Compact MIDI event list (Cubase-style List Editor lite) for the
    /// MIDI TOOLS accordion: shows the track's notes in timeline order
    /// with beat, pitch name, velocity, length and mute marker; pressing
    /// a row selects that note, and the M / X buttons mute or delete it.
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
        // Full-width rows so each event stays on its own line inside the
        // MIDI TOOLS wrap instead of collapsing into narrow columns.
        let row_width = if self.compact_layout.get() { 252 } else { 372 };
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
            let row_button = ButtonView::new(label.clone())
                .content(View::Text(label).font_size(10))
                .action_id(format!("piano.list.select.{index}"))
                .secondary()
                .tooltip("Select this note in the piano roll")
                .on_press(move |_| {
                    selected_state.set(Some(index));
                    multi_state.set(Vec::new());
                    status.set(format!("LIST: NOTE {pitch_name} @ {start:.2} SELECTED"));
                });
            let is_muted = note.muted;
            let mute_core = self.core.clone();
            let mute_notes = self.piano_notes.clone();
            let mute_track = self.piano_track.clone();
            let mute_status = self.status.clone();
            let mute_button = ButtonView::new(if is_muted { "Unmute note" } else { "Mute note" })
                .content(View::Text("M".to_owned()).font_size(10))
                .action_id(format!("piano.list.mute.{index}"))
                .secondary()
                .small()
                .tooltip(if is_muted {
                    "Unmute this note"
                } else {
                    "Mute this note"
                })
                .on_press(move |_| {
                    let Some(core) = &mute_core else { return };
                    let changed =
                        core.set_selected_notes_muted(mute_track.get(), &[index], !is_muted);
                    if changed > 0 {
                        crate::ameui::republish_notes_from_engine(core, &mute_notes);
                        mute_status.set(
                            if is_muted {
                                "LIST: UNMUTED NOTE"
                            } else {
                                "LIST: MUTED NOTE"
                            }
                            .to_owned(),
                        );
                    }
                });
            let delete_core = self.core.clone();
            let delete_notes = self.piano_notes.clone();
            let delete_track = self.piano_track.clone();
            let delete_selected = self.selected_note.clone();
            let delete_multi = self.selected_notes.clone();
            let delete_status = self.status.clone();
            let delete_button = ButtonView::new("Delete note")
                .content(View::Text("X".to_owned()).font_size(10))
                .action_id(format!("piano.list.delete.{index}"))
                .secondary()
                .small()
                .tooltip("Delete this note (one undo entry)")
                .on_press(move |_| {
                    let Some(core) = &delete_core else { return };
                    let removed = core.delete_selected_notes(delete_track.get(), &[index]);
                    if removed > 0 {
                        crate::ameui::republish_notes_from_engine(core, &delete_notes);
                        delete_selected.set(None);
                        delete_multi.set(Vec::new());
                        delete_status.set("LIST: NOTE DELETED".to_owned());
                    }
                });
            views.push(
                View::HStack(vec![
                    View::from(row_button).grow(1),
                    mute_button.into(),
                    delete_button.into(),
                ])
                .frame(Some(row_width), None),
            );
        }
        if total > LIMIT {
            views.push(View::Caption(format!("SHOWING {LIMIT} OF {total} NOTES")));
        }
        views
    }
}
