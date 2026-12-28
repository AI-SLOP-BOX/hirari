/// Grid-split and divide selection transforms: split selected notes at
/// interior grid boundaries or into equal ratchet parts, through the
/// canonical selection and single-undo note contract path.
impl HirariCore {
    /// Split every selected note of `track_id` at each grid boundary
    /// strictly inside it, in one undo step. The grid is anchored at the
    /// track start, so bar-aligned grids cut at whole grid steps.
    /// Metadata is preserved on every piece. Returns the number of notes
    /// added; zero records no undo.
    pub fn split_selected_notes_at_grid(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        grid_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || grid_samples == 0 {
            return 0;
        }
        let added = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut pieces: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
            let mut updates: Vec<(usize, u64)> = Vec::new();
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    continue;
                };
                let Some(first) = note
                    .start_sample
                    .checked_add(grid_samples - (note.start_sample % grid_samples))
                else {
                    continue;
                };
                let mut cuts: Vec<u64> = Vec::new();
                let mut cut = first;
                while cut < end {
                    cuts.push(cut);
                    match cut.checked_add(grid_samples) {
                        Some(next) => cut = next,
                        None => break,
                    }
                }
                if cuts.is_empty() {
                    continue;
                }
                updates.push((storage, cuts[0] - note.start_sample));
                for index in 0..cuts.len() {
                    let start = cuts[index];
                    let segment_end = cuts.get(index + 1).copied().unwrap_or(end);
                    let mut piece = notes[storage].clone();
                    piece.start_sample = start;
                    piece.length_samples = segment_end - start;
                    pieces.push(piece);
                    if notes.len() + pieces.len() > 100_000 {
                        return false;
                    }
                }
            }
            if pieces.is_empty() {
                return false;
            }
            for (storage, length) in updates {
                notes[storage].length_samples = length;
            }
            added.set(pieces.len());
            notes.extend(pieces);
            true
        });
        if applied { added.get() } else { 0 }
    }

    /// Divide each selected note of `track_id` into `divisions` equal
    /// ratchet pieces (2 = one extra retrigger, 4 = three), in one undo
    /// step. Notes shorter than `divisions` samples are skipped. Every
    /// piece inherits the original metadata and spans an equal share of
    /// the note length (the last piece takes any remainder). Returns the
    /// number of notes added; zero records no undo.
    pub fn divide_selected_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        divisions: u32,
    ) -> usize {
        if note_indexes.is_empty() || !(2..=64).contains(&divisions) {
            return 0;
        }
        let added = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut pieces: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
            let mut updates: Vec<(usize, u64)> = Vec::new();
            for &storage in &selected {
                let note = &notes[storage];
                let length = note.length_samples;
                if length < u64::from(divisions) {
                    continue;
                }
                let segment = length / u64::from(divisions);
                if segment == 0 {
                    continue;
                }
                updates.push((storage, segment));
                for part in 1..u64::from(divisions) {
                    let start = note.start_sample + segment * part;
                    let remaining = length - segment * part;
                    let part_length = if part + 1 == u64::from(divisions) {
                        remaining
                    } else {
                        segment
                    };
                    let mut piece = note.clone();
                    piece.start_sample = start;
                    piece.length_samples = part_length;
                    pieces.push(piece);
                    if notes.len() + pieces.len() > 100_000 {
                        return false;
                    }
                }
            }
            if pieces.is_empty() {
                return false;
            }
            for (storage, length) in updates {
                notes[storage].length_samples = length;
            }
            added.set(pieces.len());
            notes.extend(pieces);
            true
        });
        if applied { added.get() } else { 0 }
    }
}
