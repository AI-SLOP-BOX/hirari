/// Scale-aware selection transform: move every selected note of
/// `track_id` to the next (direction > 0) or previous (direction < 0)
/// pitch that belongs to the project scale, in one undo step. Notes
/// already outside the scale snap to the closest scale note in that
/// direction. Other tracks and unselected notes are untouched; returns
/// false (no undo) when no selected pitch can move.
impl HirariCore {
    pub fn transpose_selected_notes_diatonic(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        direction: i32,
    ) -> bool {
        if note_indexes.is_empty() || direction == 0 {
            return false;
        }
        let Ok(tonal) = self.tonal.lock() else {
            return false;
        };
        let step = if direction > 0 { 1i32 } else { -1i32 };
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut updates: Vec<(usize, u8)> = Vec::new();
            for &storage in &selected {
                let old = i32::from(notes[storage].pitch);
                let mut candidate = old + step;
                let mut next = old;
                while (0..=127).contains(&candidate) {
                    if tonal.is_note_in_scale(candidate) {
                        next = candidate;
                        break;
                    }
                    candidate += step;
                }
                if next != old {
                    updates.push((storage, next as u8));
                }
            }
            if updates.is_empty() {
                return false;
            }
            for (storage, pitch) in updates {
                notes[storage].pitch = pitch;
            }
            true
        });
        applied && matched > 0
    }
}
