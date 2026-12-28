/// Note mute (Cubase-style Mute Notes): muted notes stay in the project
/// and every editor, but the packed playback snapshot excludes them, so
/// they play silent. Both calls share the canonical selection resolution
/// and single-undo commit path of the selection transforms.
impl HirariCore {
    /// Set the mute flag on the selected notes of `track_id` in one undo
    /// step. Returns the number of notes whose flag changed; zero records
    /// no undo.
    pub fn set_selected_notes_muted(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        muted: bool,
    ) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            let mut count = 0usize;
            for storage in selected {
                if notes[storage].muted != muted {
                    notes[storage].muted = muted;
                    count += 1;
                }
            }
            if count == 0 {
                return false;
            }
            changed.set(count);
            true
        });
        if applied { changed.get() } else { 0 }
    }

    /// Toggle the mute flag on the selected notes of `track_id` in one
    /// undo step: when every selected note is already muted they all
    /// unmute, otherwise they all mute. Returns the number of notes
    /// changed and the target mute state; None records no undo.
    pub fn toggle_selected_notes_mute(
        &self,
        track_id: u32,
        note_indexes: &[usize],
    ) -> Option<(usize, bool)> {
        if note_indexes.is_empty() {
            return None;
        }
        let changed = std::cell::Cell::new(0usize);
        let target_state = std::cell::Cell::new(false);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let target = !selected.iter().all(|&storage| notes[storage].muted);
            let mut count = 0usize;
            for storage in selected {
                if notes[storage].muted != target {
                    notes[storage].muted = target;
                    count += 1;
                }
            }
            if count == 0 {
                return false;
            }
            changed.set(count);
            target_state.set(target);
            true
        });
        if applied {
            Some((changed.get(), target_state.get()))
        } else {
            None
        }
    }

    /// Mute or unmute every note of `track_id` in one undo step.
    /// Returns the number of notes whose flag changed; zero records no
    /// undo.
    pub fn set_all_notes_muted(&self, track_id: u32, muted: bool) -> usize {
        if track_id == 0 {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut count = 0usize;
            for note in notes.iter_mut().filter(|note| note.track_id == track_id) {
                if note.muted != muted {
                    note.muted = muted;
                    count += 1;
                }
            }
            if count == 0 {
                return false;
            }
            changed.set(count);
            true
        });
        if applied { changed.get() } else { 0 }
    }

    /// Delete every muted note of `track_id` in one undo step. Other
    /// tracks keep their muted notes; unmuted notes of the track stay
    /// untouched. Returns the number of notes removed; zero records no
    /// undo.
    pub fn delete_muted_notes(&self, track_id: u32) -> usize {
        if track_id == 0 {
            return 0;
        }
        let removed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut indexes: Vec<usize> = notes
                .iter()
                .enumerate()
                .filter(|(_, note)| note.track_id == track_id && note.muted)
                .map(|(index, _)| index)
                .collect();
            if indexes.is_empty() {
                return false;
            }
            indexes.sort_unstable();
            for &index in indexes.iter().rev() {
                notes.remove(index);
            }
            removed.set(indexes.len());
            true
        });
        if applied { removed.get() } else { 0 }
    }
}
