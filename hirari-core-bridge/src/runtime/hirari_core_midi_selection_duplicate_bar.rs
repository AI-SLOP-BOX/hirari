/// Duplicate-selection-to-next-bar transform: copies the selected notes
/// one bar later (bar length from the project meter map at the earliest
/// selected note), through the canonical selection and single-undo path.
impl HirariCore {
    /// Duplicate every selected note of `track_id` one bar later, in one
    /// undo step. The bar length comes from the time signature in force at
    /// the earliest selected note (4/4 when the meter map has no entry).
    /// Copies inherit all metadata; originals, unselected notes and other
    /// tracks are untouched. Returns the number of copies added; zero
    /// records no undo.
    pub fn duplicate_selected_notes_to_next_bar(
        &self,
        track_id: u32,
        note_indexes: &[usize],
    ) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let added = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let Some(earliest) = selected.iter().map(|&index| notes[index].start_sample).min()
            else {
                return false;
            };
            let earliest_beat = self.samples_to_beats(earliest);
            let mut numerator = 4.0f64;
            let mut denominator = 4.0f64;
            for event in self.get_time_signature_events().chunks_exact(3) {
                let (beat, num, den) = (event[0], event[1], event[2]);
                if beat.is_finite()
                    && beat <= earliest_beat + 1.0e-6
                    && num.fract() == 0.0
                    && (1.0..=32.0).contains(&num)
                    && [1.0, 2.0, 4.0, 8.0, 16.0, 32.0].contains(&den)
                {
                    numerator = num;
                    denominator = den;
                }
            }
            let bar_beats = (numerator * 4.0 / denominator).max(0.0625);
            let offset = self.beats_to_samples(bar_beats);
            if offset == 0 {
                return false;
            }
            let mut copies: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
            for &storage in &selected {
                let mut copy = notes[storage].clone();
                let Some(start) = copy.start_sample.checked_add(offset) else {
                    return false;
                };
                copy.start_sample = start;
                copies.push(copy);
                if notes.len() + copies.len() > 100_000 {
                    return false;
                }
            }
            added.set(copies.len());
            notes.extend(copies);
            true
        });
        if applied { added.get() } else { 0 }
    }
}
