/// Strum selection transform: spreads selected notes that share a chord
/// onset into a strum using the canonical selection and single-undo path.
impl HirariCore {
    /// Spread the selected notes of `track_id` into a strum from their
    /// earliest start: notes are ordered by start, then by pitch
    /// ascending (or descending when `descending`), and each following
    /// note is moved to `anchor + position * spread_samples`, keeping
    /// its length and metadata. Other tracks and unselected notes are
    /// untouched. One undo step. Returns the number of notes whose start
    /// moved; zero records no undo (fewer than 2 resolved notes, zero
    /// spread or nothing would move).
    pub fn strum_selected_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        spread_samples: u64,
        descending: bool,
    ) -> usize {
        if note_indexes.is_empty() || spread_samples == 0 {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.len() < 2 {
                return false;
            }
            selected.sort_by(|&a, &b| {
                let start = notes[a].start_sample.cmp(&notes[b].start_sample);
                if start != std::cmp::Ordering::Equal {
                    start
                } else if descending {
                    notes[b].pitch.cmp(&notes[a].pitch).then(a.cmp(&b))
                } else {
                    notes[a].pitch.cmp(&notes[b].pitch).then(a.cmp(&b))
                }
            });
            let anchor = notes[selected[0]].start_sample;
            let mut moves: Vec<(usize, u64)> = Vec::new();
            for (position, &storage) in selected.iter().enumerate() {
                let Some(offset) = spread_samples.checked_mul(position as u64) else {
                    return false;
                };
                let Some(target) = anchor.checked_add(offset) else {
                    return false;
                };
                if target != notes[storage].start_sample {
                    moves.push((storage, target));
                }
            }
            if moves.is_empty() {
                return false;
            }
            changed.set(moves.len());
            for (storage, target) in moves {
                notes[storage].start_sample = target;
            }
            true
        });
        if applied { changed.get() } else { 0 }
    }
}
