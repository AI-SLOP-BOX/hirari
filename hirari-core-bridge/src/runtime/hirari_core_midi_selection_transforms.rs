/// Selection-scoped MIDI note transforms on one track's authoring note
/// contracts. Both operate on canonical editor indexes (the sorted
/// `(track_id, start_sample, pitch)` order `midi_notes_json` returns), skip
/// indexes on other tracks, and publish through the same single-undo path as
/// legato/quantize.
impl HirariCore {
    fn canonical_selected_track_notes(
        notes: &[crate::project_contracts::MidiNoteContract],
        track_id: u32,
        note_indexes: &[usize],
    ) -> Vec<usize> {
        let mut canonical: Vec<usize> = (0..notes.len()).collect();
        canonical.sort_by_key(|&index| {
            (
                notes[index].track_id,
                notes[index].start_sample,
                notes[index].pitch,
            )
        });
        let mut wanted = note_indexes.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        wanted
            .into_iter()
            .filter_map(|index| canonical.get(index).copied())
            .filter(|&storage| notes[storage].track_id == track_id)
            .collect()
    }

    /// Retrograde (time-reverse) the selected notes of `track_id` inside
    /// their combined sample span, in one undo step. Each selected note
    /// `[start, end)` is mirrored to `[span_start + span_end - end,
    /// span_start + span_end - start)`, preserving its length and the
    /// relative spacing of the selection. Notes on other tracks and
    /// unselected notes are untouched. Returns false — recording no undo —
    /// for an empty/resolved-empty selection or when nothing would move.
    pub fn retrograde_selected_notes(&self, track_id: u32, note_indexes: &[usize]) -> bool {
        if note_indexes.is_empty() {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.len() < 2 {
                return false;
            }
            let mut span_start = u64::MAX;
            let mut span_end = 0u64;
            for &storage in &selected {
                let note = &notes[storage];
                span_start = span_start.min(note.start_sample);
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    return false;
                };
                span_end = span_end.max(end);
            }
            let total = span_start as i128 + span_end as i128;
            let mut starts = Vec::with_capacity(selected.len());
            for &storage in &selected {
                let note = &notes[storage];
                let old_end = note.start_sample as i128 + note.length_samples as i128;
                let new_start = total - old_end;
                if new_start < 0 || new_start > u64::MAX as i128 {
                    return false;
                }
                starts.push((storage, new_start as u64));
            }
            let mut changed = 0usize;
            for (storage, new_start) in starts {
                if notes[storage].start_sample != new_start {
                    notes[storage].start_sample = new_start;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }

    /// Invert the selected notes' pitch contour of `track_id` around their
    /// own pitch midpoint (`new_pitch = min_pitch + max_pitch - pitch`), in
    /// one undo step. The exact-range reflection never leaves 0..=127 and
    /// swaps the selection's high and low notes. Unselected notes and other
    /// tracks are untouched. Returns false — recording no undo — for an
    /// empty/resolved-empty selection or a pitch-symmetric selection.
    pub fn invert_selected_notes_pitch(&self, track_id: u32, note_indexes: &[usize]) -> bool {
        if note_indexes.is_empty() {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.len() < 2 {
                return false;
            }
            let mut min_pitch = u8::MAX;
            let mut max_pitch = 0u8;
            for &storage in &selected {
                min_pitch = min_pitch.min(notes[storage].pitch);
                max_pitch = max_pitch.max(notes[storage].pitch);
            }
            if min_pitch == max_pitch {
                return false;
            }
            let total = u16::from(min_pitch) + u16::from(max_pitch);
            let mut changed = 0usize;
            for &storage in &selected {
                let old = notes[storage].pitch;
                let new_pitch = (total - u16::from(old)) as u8;
                if new_pitch != old {
                    notes[storage].pitch = new_pitch;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }
}
