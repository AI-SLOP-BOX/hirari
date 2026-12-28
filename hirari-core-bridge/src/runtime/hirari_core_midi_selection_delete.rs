/// General selection delete: removes the selected notes of one track in
/// one undo step through the canonical selection resolution and note
/// contract publish path shared with the other selection transforms.
impl HirariCore {
    /// Delete every selected note of `track_id`, in one undo step.
    /// Unselected notes and other tracks are untouched. Returns the
    /// number of notes removed; zero records no undo.
    pub fn delete_selected_notes(&self, track_id: u32, note_indexes: &[usize]) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let removed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            selected.sort_unstable();
            selected.dedup();
            if selected.is_empty() {
                return false;
            }
            removed.set(selected.len());
            for &storage in selected.iter().rev() {
                notes.remove(storage);
            }
            true
        });
        if applied { removed.get() } else { 0 }
    }
}
