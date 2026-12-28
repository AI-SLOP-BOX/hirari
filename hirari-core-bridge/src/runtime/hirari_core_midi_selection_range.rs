/// Range-scoped MIDI selection transforms: split selected notes at a
/// sample position and crop them to a range. Both use the canonical
/// selection resolution and single-undo commit path of
/// `hirari_core_midi_selection_transforms.rs`.
impl HirariCore {
    /// Split every selected note of `track_id` that strictly spans
    /// `split_sample` into two notes at that position, in one undo step.
    /// The left half keeps the original start and metadata; the right
    /// half starts at `split_sample` and inherits pitch, velocity and all
    /// authoring metadata. Unselected notes and other tracks are
    /// untouched. Returns the number of notes split; zero records no
    /// undo.
    pub fn split_selected_notes_at_sample(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        split_sample: u64,
    ) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let split = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            let mut crossing: Vec<(usize, u64)> = Vec::new();
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    continue;
                };
                if note.start_sample < split_sample && split_sample < end {
                    crossing.push((storage, end));
                }
            }
            if crossing.is_empty() {
                return false;
            }
            // Append the right halves first so the left-half storage
            // indexes stay valid while appending.
            for &(storage, end) in &crossing {
                let mut right = notes[storage].clone();
                right.start_sample = split_sample;
                right.length_samples = end - split_sample;
                notes.push(right);
            }
            for &(storage, _) in &crossing {
                let left = &mut notes[storage];
                left.length_samples = split_sample - left.start_sample;
            }
            split.set(crossing.len());
            true
        });
        if applied { split.get() } else { 0 }
    }

    /// Crop the selected notes of `track_id` to `[range_start,
    /// range_end)`: selected notes wholly outside are removed, notes
    /// crossing a boundary are trimmed to it, and notes already inside
    /// are kept untouched. One undo step. An empty or inverted range
    /// records no undo. Returns the number of notes changed or removed.
    pub fn crop_selected_notes_to_range(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        range_start: u64,
        range_end: u64,
    ) -> usize {
        if note_indexes.is_empty() || range_end <= range_start {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            let mut remove: Vec<usize> = Vec::new();
            let mut trimmed = 0usize;
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    continue;
                };
                if end <= range_start || note.start_sample >= range_end {
                    remove.push(storage);
                    continue;
                }
                let new_start = note.start_sample.max(range_start);
                let new_end = end.min(range_end);
                if new_start != note.start_sample || new_end != end {
                    notes[storage].start_sample = new_start;
                    notes[storage].length_samples = new_end - new_start;
                    trimmed += 1;
                }
            }
            let total = remove.len() + trimmed;
            if total == 0 {
                return false;
            }
            remove.sort_unstable();
            remove.dedup();
            for &storage in remove.iter().rev() {
                notes.remove(storage);
            }
            changed.set(total);
            true
        });
        if applied { changed.get() } else { 0 }
    }
}
