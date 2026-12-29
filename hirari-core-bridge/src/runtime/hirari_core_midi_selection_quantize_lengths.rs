/// Quantize selected note lengths to whole grid steps (Cubase Logical
/// Editor "Quantize Lengths"): rounds each selected note's length to the
/// nearest multiple of the grid step, never below one step.
impl HirariCore {
    /// Quantize every selected note length of `track_id` to the nearest
    /// multiple of `grid_samples` (minimum one step), in one undo step.
    /// Unselected notes and other tracks are untouched. Returns the number
    /// of notes whose length changed; zero records no undo.
    pub fn quantize_selected_notes_lengths(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        grid_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || grid_samples == 0 {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut updates: Vec<(usize, u64)> = Vec::new();
            for storage in selected {
                let length = notes[storage].length_samples;
                let steps = ((length.saturating_add(grid_samples / 2)) / grid_samples).max(1);
                let Some(quantized) = steps.checked_mul(grid_samples) else {
                    continue;
                };
                if quantized != length {
                    updates.push((storage, quantized));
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
