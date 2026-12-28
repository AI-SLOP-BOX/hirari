/// Selection transforms that change the note count or scale velocities.
/// They share the canonical selection resolution and single-undo commit
/// path of `hirari_core_midi_selection_transforms.rs`.
impl HirariCore {
    /// Merge the selected notes of `track_id` into one note spanning their
    /// combined sample range, in one undo step. The kept note is the one
    /// with the earliest start (ties: lower pitch) and keeps its pitch,
    /// velocity, articulation and all other authoring metadata; the other
    /// selected notes are removed. Unselected notes and other tracks are
    /// untouched. Refused (no undo) for fewer than two resolved notes or an
    /// empty span.
    pub fn merge_selected_notes(&self, track_id: u32, note_indexes: &[usize]) -> bool {
        if note_indexes.is_empty() {
            return false;
        }
        self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.len() < 2 {
                return false;
            }
            let mut span_start = u64::MAX;
            let mut span_end = 0u64;
            let mut keep = selected[0];
            let mut keep_key = (notes[keep].start_sample, notes[keep].pitch);
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    return false;
                };
                span_start = span_start.min(note.start_sample);
                span_end = span_end.max(end);
                let key = (note.start_sample, note.pitch);
                if key < keep_key {
                    keep_key = key;
                    keep = storage;
                }
            }
            if span_end <= span_start {
                return false;
            }
            let mut remove: Vec<usize> = selected
                .into_iter()
                .filter(|storage| *storage != keep)
                .collect();
            remove.sort_unstable();
            remove.dedup();
            if remove.is_empty() {
                return false;
            }
            let keep_after_removals =
                keep - remove.iter().filter(|storage| **storage < keep).count();
            notes[keep_after_removals].start_sample = span_start;
            notes[keep_after_removals].length_samples = span_end - span_start;
            for &storage in remove.iter().rev() {
                notes.remove(storage);
            }
            true
        })
    }

    /// Delete the selected notes of `track_id` strictly shorter than
    /// `length_samples`, in one undo step. Returns the number of removed
    /// notes; zero (no undo) when no selected note is shorter. Equal-length
    /// notes survive, other tracks and unselected notes are untouched.
    pub fn delete_selected_short_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        length_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || length_samples == 0 {
            return 0;
        }
        let removed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            let mut remove: Vec<usize> = selected
                .into_iter()
                .filter(|&storage| {
                    notes[storage].length_samples > 0
                        && notes[storage].length_samples < length_samples
                })
                .collect();
            remove.sort_unstable();
            remove.dedup();
            if remove.is_empty() {
                return false;
            }
            removed.set(remove.len());
            for &storage in remove.iter().rev() {
                notes.remove(storage);
            }
            true
        });
        if applied { removed.get() } else { 0 }
    }

    /// Scale the velocities of the selected notes of `track_id` by
    /// `percent` (110 = +10%, 90 = -10%), rounding to nearest and clamping
    /// to 1..=127, in one undo step. Returns the number of notes whose
    /// velocity changed; zero (no undo) for an empty selection, zero
    /// percent, or a selection already clamped to the same values.
    pub fn scale_selected_notes_velocity(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        percent: u32,
    ) -> usize {
        if note_indexes.is_empty() || percent == 0 {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            let mut changed_count = 0usize;
            for storage in selected {
                let old = notes[storage].velocity;
                let scaled =
                    ((u32::from(old) * percent + 50) / 100).clamp(1, 127) as u8;
                if scaled != old {
                    notes[storage].velocity = scaled;
                    changed_count += 1;
                }
            }
            if changed_count == 0 {
                return false;
            }
            changed.set(changed_count);
            true
        });
        if applied { changed.get() } else { 0 }
    }
}
