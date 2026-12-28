/// Repeat a MIDI selection in time to fill a range (Cubase-style repeat
/// to locators/cycle). Uses the canonical selection resolution and the
/// single-undo commit path of the selection transforms.
impl HirariCore {
    /// Repeat the selected notes of `track_id` forward in time from the
    /// selection's earliest start until `range_end`: the selection's
    /// combined span is the pattern length, and each repeat is a full
    /// copy shifted by whole pattern lengths (metadata preserved; copies
    /// whose start would reach or pass `range_end` are skipped). The
    /// original notes and unselected/other-track notes are untouched.
    /// One undo step. Returns the number of notes added; zero records no
    /// undo (empty selection, empty span or nothing fits before
    /// `range_end`).
    pub fn repeat_selected_notes_to_range(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        range_start: u64,
        range_end: u64,
    ) -> usize {
        if note_indexes.is_empty() || range_end <= range_start {
            return 0;
        }
        let added = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut span_start = u64::MAX;
            let mut span_end = 0u64;
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    return false;
                };
                span_start = span_start.min(note.start_sample);
                span_end = span_end.max(end);
            }
            let span = span_end.saturating_sub(span_start);
            if span == 0 || range_end <= span_start.saturating_add(span) {
                return false;
            }
            let pattern: Vec<crate::project_contracts::MidiNoteContract> =
                selected.iter().map(|&storage| notes[storage].clone()).collect();
            let max_copies = (range_end - 1 - span_start) / span;
            if max_copies == 0 {
                return false;
            }
            let mut copies: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
            for copy in 1..=max_copies {
                let Some(offset) = span.checked_mul(copy) else {
                    break;
                };
                for note in &pattern {
                    let Some(start) = note.start_sample.checked_add(offset) else {
                        break;
                    };
                    if start >= range_end || notes.len() + copies.len() >= 100_000 {
                        continue;
                    }
                    let mut repeated = note.clone();
                    repeated.start_sample = start;
                    copies.push(repeated);
                }
            }
            if copies.is_empty() {
                return false;
            }
            added.set(copies.len());
            notes.extend(copies);
            true
        });
        if applied { added.get() } else { 0 }
    }
}
