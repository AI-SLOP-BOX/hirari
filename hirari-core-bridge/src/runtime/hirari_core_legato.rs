impl HirariCore {
    /// Selection-scoped legato over one track's authoring notes, in one
    /// native undo step (the `mutate_midi_note_contracts` idiom the
    /// quantize/track transforms in `hirari_core_engine_midi_io.rs` share
    /// via their scheduled-note publish path).
    ///
    /// `note_indexes` are indexes into the canonical editor order — the
    /// `(track_id, start_sample, pitch)` sorting `midi_notes_json` returns
    /// and the piano-roll mirror keeps — not raw storage positions, so a
    /// UI selection index selects the same note here. Indexes outside the
    /// list or on another track are skipped; an empty (or fully skipped)
    /// selection is refused with `empty_selection` and records no undo.
    ///
    /// The edit itself runs the piano-roll editor's `legato_selected` on
    /// the track's notes converted to beats, with the resolved selection
    /// as the editor's selected note IDs. Editor semantics carried over
    /// verbatim: a selected note extends to the next note of the *same
    /// pitch* whose start is at or after the selected note's current end
    /// (an unselected note may be that next-note anchor, but is never
    /// lengthened itself). Consequences, by construction:
    /// - the last same-pitch note on the track has no anchor and is
    ///   unchanged;
    /// - a same-pitch note starting before the selected note's end
    ///   (an overlap) is not an anchor — the extension reaches past it
    ///   to the first same-pitch start at/after the end, if any;
    /// - chord notes at the same start have different pitches, so each
    ///   extends independently to its own pitch's next note, and a
    ///   same-pitch duplicate at the same start is never an anchor.
    ///
    /// The wrapper additionally restricts anchors to the requested
    /// track (the editor's flat list has no track concept) and counts
    /// only notes whose sample length actually changes: an
    /// already-legato selection (or one with no anchor) reports
    /// `legato_no_change` and records no undo entry, rather than the
    /// editor's bare boolean.
    fn legato_selected_counts(
        &self,
        track_id: u32,
        note_indexes: &[usize],
    ) -> Result<(usize, usize), &'static str> {
        if note_indexes.is_empty() {
            return Err("empty_selection");
        }
        let mut wanted = note_indexes.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        let matched = std::cell::Cell::new(0usize);
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            // Canonical editor order: the order `midi_notes_json` (and
            // therefore the UI mirror the indexes came from) uses.
            let mut canonical: Vec<usize> = (0..notes.len()).collect();
            canonical.sort_by_key(|&index| {
                (
                    notes[index].track_id,
                    notes[index].start_sample,
                    notes[index].pitch,
                )
            });
            let mut storage_selected: Vec<usize> = Vec::new();
            for &index in &wanted {
                if let Some(&storage) = canonical.get(index) {
                    if notes[storage].track_id == track_id {
                        storage_selected.push(storage);
                    }
                }
            }
            matched.set(storage_selected.len());
            if storage_selected.is_empty() {
                return false;
            }
            // The editor's flat list: this track's notes only, in
            // canonical order. IDs are subset positions, mapped back to
            // storage positions after the editor pass.
            let track_storage: Vec<usize> = canonical
                .iter()
                .copied()
                .filter(|&storage| notes[storage].track_id == track_id)
                .collect();
            let mut rust_notes: Vec<crate::piano_roll_editor::MidiNoteRust> = track_storage
                .iter()
                .enumerate()
                .map(|(position, &storage)| {
                    let note = &notes[storage];
                    let start_beat = self.samples_to_beats(note.start_sample);
                    let end_beat =
                        self.samples_to_beats(note.start_sample.saturating_add(note.length_samples));
                    crate::piano_roll_editor::MidiNoteRust {
                        id: (position + 1) as u32,
                        pitch: note.pitch,
                        velocity: note.velocity,
                        start_beat,
                        duration: (end_beat - start_beat).max(0.0),
                    }
                })
                .collect();
            let original_durations: Vec<f64> =
                rust_notes.iter().map(|note| note.duration).collect();
            let mut editor = crate::piano_roll_editor::PianoRollOrchestrator::new();
            editor.selection = storage_selected
                .iter()
                .filter_map(|storage| {
                    track_storage
                        .iter()
                        .position(|candidate| candidate == storage)
                        .map(|position| (position + 1) as u32)
                })
                .collect();
            if !editor.legato_selected(&mut rust_notes) {
                return false;
            }
            let mut local_changed = 0usize;
            for (position, &storage) in track_storage.iter().enumerate() {
                if rust_notes[position].duration == original_durations[position] {
                    continue;
                }
                let end_beat = rust_notes[position].start_beat + rust_notes[position].duration;
                if !end_beat.is_finite() || end_beat <= rust_notes[position].start_beat {
                    return false;
                }
                // Resolve the editor's target beat back to the anchor
                // note's exact start sample when it matches one (the
                // usual case), avoiding a beat round-trip off-by-one;
                // fall back to converting the beat directly.
                let exact_end = track_storage.iter().zip(&rust_notes).find_map(
                    |(candidate_storage, candidate)| {
                        (candidate.pitch == rust_notes[position].pitch
                            && (candidate.start_beat - end_beat).abs() <= 1e-9)
                            .then_some(notes[*candidate_storage].start_sample)
                    },
                );
                let end_sample = exact_end.unwrap_or_else(|| self.beats_to_samples(end_beat));
                if end_sample <= notes[storage].start_sample {
                    return false;
                }
                let new_length = end_sample - notes[storage].start_sample;
                if new_length != notes[storage].length_samples {
                    notes[storage].length_samples = new_length;
                    local_changed += 1;
                }
            }
            changed.set(local_changed);
            local_changed > 0
        });
        if matched.get() == 0 {
            return Err("empty_selection");
        }
        if !applied {
            return Err(if changed.get() == 0 {
                "legato_no_change"
            } else {
                "legato_rejected"
            });
        }
        Ok((matched.get(), changed.get()))
    }

    /// Plain twin of [`HirariCore::legato_selected_notes_diagnostic_json`]:
    /// extends each selected note of `track_id` to the next same-pitch
    /// note on that track (see `legato_selected_counts` for the exact
    /// semantics) in one undo step. Returns false — recording no undo —
    /// for an empty/unresolvable selection or when no selected note
    /// would change length.
    pub fn legato_selected_notes(&self, track_id: u32, note_indexes: &[usize]) -> bool {
        self.legato_selected_counts(track_id, note_indexes)
            .is_ok()
    }

    /// Diagnostic twin of [`HirariCore::legato_selected_notes`]: on
    /// success reports the resolved `matched` selection size and the
    /// `changed` count of notes whose length actually grew.
    pub fn legato_selected_notes_diagnostic_json(
        &self,
        track_id: u32,
        note_indexes: &[usize],
    ) -> String {
        match self.legato_selected_counts(track_id, note_indexes) {
            Ok((matched, changed)) => serde_json::json!({
                "ok": true,
                "operation": "legato_selected_notes",
                "track_id": track_id,
                "matched": matched,
                "changed": changed,
            })
            .to_string(),
            Err(code) => serde_json::json!({
                "ok": false,
                "code": code,
                "retryable": false,
                "track_id": track_id,
            })
            .to_string(),
        }
    }
}
