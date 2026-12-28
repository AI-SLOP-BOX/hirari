/// Make-monophonic selection transform: trim overlapping selected notes
/// to the next note start on the same track (Cubase "Delete Overlaps
/// (mono)"-style). Shares the canonical selection and single-undo path.
impl HirariCore {
    /// Trim each selected note of `track_id` that extends past the start
    /// of another note on the same track (any pitch). Notes that start at
    /// the same sample are left unchanged; other tracks are untouched.
    /// One undo step. Returns the number of notes trimmed; zero records
    /// no undo.
    pub fn make_selected_notes_monophonic(
        &self,
        track_id: u32,
        note_indexes: &[usize],
    ) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let trimmed = std::cell::Cell::new(0usize);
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
            let mut count = 0usize;
            for storage in selected {
                let note = &mut notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    continue;
                };
                let next_start = starts
                    .iter()
                    .copied()
                    .filter(|&start| start > note.start_sample && start < end)
                    .min();
                if let Some(next_start) = next_start {
                    let new_length = next_start - note.start_sample;
                    if new_length < note.length_samples {
                        note.length_samples = new_length;
                        count += 1;
                    }
                }
            }
            if count == 0 {
                return false;
            }
            trimmed.set(count);
            true
        });
        if applied { trimmed.get() } else { 0 }
    }
}
