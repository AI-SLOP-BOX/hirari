impl HirariAmeApp {
    /// Edit > MIDI Selection and CMD+K palette entry point: runs one of
    /// the shared piano-roll selection transforms against the current
    /// selection and track, with the same status/refusal/selection
    /// semantics as the piano tool-row buttons.
    pub(in crate::ameui) fn midi_selection_transform_menu_action(&self, action_id: &str) -> bool {
        let Some(kind) = crate::ameui::cards::midi_selection_transform_runner::MidiSelectionTransform::from_menu_action_id(action_id) else {
            return false;
        };
        if self.arrange_locked.get() {
            self.set_transport_feedback("Arrange is locked".to_owned());
            return false;
        }
        let Some(core) = &self.core else {
            self.set_transport_feedback("MIDI edit FAILED".to_owned());
            return false;
        };
        let track_id = self.piano_track.get();
        if track_id == 0 {
            self.set_transport_feedback("No track selected".to_owned());
            return false;
        }
        let mut indexes = self.selected_notes.get();
        if let Some(primary) = self.selected_note.get() {
            if !indexes.contains(&primary) {
                indexes.push(primary);
            }
        }
        indexes.sort_unstable();
        indexes.dedup();
        if indexes.is_empty() && kind.needs_selection() {
            self.set_transport_feedback("No note selected".to_owned());
            return false;
        }
        let notes = self.piano_notes.clone();
        match crate::ameui::cards::midi_selection_transform_runner::run_midi_selection_transform(
            core,
            track_id,
            &indexes,
            self.arrange_snap_division.get(),
            self.playhead_beats.get(),
            kind,
        ) {
            Ok(done) => {
                crate::ameui::republish_notes_from_engine(core, &notes);
                if done.clear_selection {
                    self.selected_note.set(None);
                    self.selected_notes.set(Vec::new());
                }
                self.status.set(done.status);
                true
            }
            Err(feedback) => {
                self.set_transport_feedback(feedback.to_owned());
                false
            }
        }
    }
}
