/// Monophonic legato selection transform: move each selected note's end
/// to the next note start on the same track (any pitch), extending gaps
/// and trimming overlaps so the track plays legato-monophonically.
impl HirariCore {
    /// Set each selected note of `track_id` to last until the next note
    /// start on the same track (any pitch), in one undo step. Notes are
    /// never shortened below one sample; the last note (no later start)
    /// stays unchanged; other tracks and unselected notes are untouched.
    /// Returns the number of notes whose length changed; zero records no
    /// undo.
    pub fn legato_selected_notes_mono(&self, track_id: u32, note_indexes: &[usize]) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let starts: Vec<u64> = notes
                .iter()
                .filter(|note| note.track_id == track_id)
                .map(|note| note.start_sample)
                .collect();
            let mut updates: Vec<(usize, u64)> = Vec::new();
            for storage in selected {
                let note = &notes[storage];
                let next_start = starts
                    .iter()
                    .copied()
                    .filter(|&start| start > note.start_sample)
                    .min();
                let Some(next_start) = next_start else {
                    continue;
                };
                let new_length = (next_start - note.start_sample).max(1);
                if new_length != note.length_samples {
                    updates.push((storage, new_length));
                }
            }
            if updates.is_empty() {
                return false;
            }
            changed.set(updates.len());
            for (storage, length) in updates {
                notes[storage].length_samples = length;
            }
            true
        });
        if applied { changed.get() } else { 0 }
    }
}
