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

    /// Set every selected note of `track_id` to the same sample length
    /// (Cubase-style fixed length), in one undo step. A zero-length target,
    /// an empty/resolved-empty selection, or a selection already at that
    /// length is refused without recording undo. Other notes and tracks are
    /// untouched.
    pub fn set_selected_notes_length(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        length_samples: u64,
    ) -> bool {
        if note_indexes.is_empty() || length_samples == 0 {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut changed = 0usize;
            for &storage in &selected {
                if notes[storage].length_samples != length_samples {
                    notes[storage].length_samples = length_samples;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }

    /// Scale the sample length of every selected note of `track_id` by
    /// `numerator / denominator` (2/1 doubles, 1/2 halves), clamped to at
    /// least one sample, in one undo step. Unselected notes and other tracks
    /// are untouched. Zero ratios, empty/resolved-empty selections, lengths
    /// that would overflow, or a selection whose lengths would not change
    /// are refused without recording undo.
    pub fn scale_selected_notes_length(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        numerator: u64,
        denominator: u64,
    ) -> bool {
        if note_indexes.is_empty() || numerator == 0 || denominator == 0 {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut new_lengths = Vec::with_capacity(selected.len());
            for &storage in &selected {
                let scaled = (u128::from(notes[storage].length_samples)
                    * u128::from(numerator)
                    / u128::from(denominator))
                .max(1);
                let Ok(scaled) = u64::try_from(scaled) else {
                    return false;
                };
                new_lengths.push((storage, scaled));
            }
            let mut changed = 0usize;
            for (storage, scaled) in new_lengths {
                if notes[storage].length_samples != scaled {
                    notes[storage].length_samples = scaled;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }


    /// Add `delta` to the velocity of every selected note of `track_id`,
    /// clamping each result to 1..=127, in one undo step. Unselected notes
    /// and other tracks are untouched. A zero delta, an empty or
    /// resolved-empty selection, or a selection where no velocity would
    /// change is refused without recording undo.
    pub fn nudge_selected_notes_velocity(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        delta: i16,
    ) -> bool {
        if note_indexes.is_empty() || delta == 0 {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut changed = 0usize;
            for &storage in &selected {
                let old = notes[storage].velocity;
                let next = (i32::from(old) + i32::from(delta)).clamp(1, 127) as u8;
                if next != old {
                    notes[storage].velocity = next;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }


    /// Write a deterministic linear velocity ramp over the selected notes
    /// of `track_id` in chronological order (equal starts by pitch):
    /// the first selected note receives `start_velocity`, the last receives
    /// `end_velocity`, and notes between interpolate linearly, rounded and
    /// clamped to 1..=127. Runs in one undo step and leaves unselected notes
    /// and other tracks untouched. Returns false — recording no undo — for
    /// out-of-range endpoints, fewer than two resolved selected notes, or
    /// when every selected velocity already matches the ramp.
    pub fn ramp_selected_notes_velocity(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        start_velocity: u8,
        end_velocity: u8,
    ) -> bool {
        if note_indexes.is_empty()
            || !(1..=127).contains(&start_velocity)
            || !(1..=127).contains(&end_velocity)
        {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let mut selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.len() < 2 {
                return false;
            }
            selected.sort_by_key(|&storage| (notes[storage].start_sample, notes[storage].pitch));
            let denominator = (selected.len() - 1) as f64;
            let mut velocities = Vec::with_capacity(selected.len());
            for (position, &storage) in selected.iter().enumerate() {
                let t = position as f64 / denominator;
                let velocity = (f64::from(start_velocity)
                    + (f64::from(end_velocity) - f64::from(start_velocity)) * t)
                    .round()
                    .clamp(1.0, 127.0) as u8;
                velocities.push((storage, velocity));
            }
            let mut changed = 0usize;
            for (storage, velocity) in velocities {
                if notes[storage].velocity != velocity {
                    notes[storage].velocity = velocity;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }


    /// Transpose the selected notes of `track_id` by `semitones`, clamping
    /// every resulting pitch to 0..=127, in one undo step. Unselected notes
    /// and other tracks are untouched. A zero or out-of-range shift, an
    /// empty/resolved-empty selection, or a selection where no pitch would
    /// change is refused without recording undo.
    pub fn transpose_selected_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        semitones: i16,
    ) -> bool {
        if note_indexes.is_empty() || semitones == 0 || !(-127..=127).contains(&semitones) {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut changed = 0usize;
            for &storage in &selected {
                let old = notes[storage].pitch;
                let next = (i32::from(old) + i32::from(semitones)).clamp(0, 127) as u8;
                if next != old {
                    notes[storage].pitch = next;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }


    /// Delete selected duplicate notes of `track_id` that share the same
    /// pitch and start sample, in one undo step. Within each duplicate group
    /// the longest note wins (ties broken by highest velocity, then earliest
    /// canonical selection order); unselected notes and other tracks are
    /// never evaluated or removed. Returns the number of notes removed: zero
    /// (and no undo entry) when fewer than two resolved notes share a
    /// pitch/start pair.
    pub fn delete_selected_double_notes(&self, track_id: u32, note_indexes: &[usize]) -> usize {
        if note_indexes.is_empty() {
            return 0;
        }
        let removed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.len() < 2 {
                return false;
            }
            let mut groups: std::collections::HashMap<(u8, u64), Vec<usize>> =
                std::collections::HashMap::new();
            for storage in selected {
                let key = (notes[storage].pitch, notes[storage].start_sample);
                groups.entry(key).or_default().push(storage);
            }
            let mut remove: Vec<usize> = Vec::new();
            for mut group in groups.into_values() {
                if group.len() < 2 {
                    continue;
                }
                let mut keep_position = 0usize;
                for position in 1..group.len() {
                    let candidate = &notes[group[position]];
                    let kept = &notes[group[keep_position]];
                    if candidate.length_samples > kept.length_samples
                        || (candidate.length_samples == kept.length_samples
                            && candidate.velocity > kept.velocity)
                    {
                        keep_position = position;
                    }
                }
                let keep = group.swap_remove(keep_position);
                for storage in group {
                    if storage != keep {
                        remove.push(storage);
                    }
                }
            }
            if remove.is_empty() {
                return false;
            }
            remove.sort_unstable();
            remove.dedup();
            for &storage in remove.iter().rev() {
                notes.remove(storage);
            }
            removed.set(remove.len());
            true
        });
        if applied {
            removed.get()
        } else {
            0
        }
    }


    /// Set the velocity of every selected note of `track_id` to the same
    /// value (1..=127), in one undo step. Unselected notes and other tracks
    /// are untouched. A zero target, an empty/resolved-empty selection, or a
    /// selection already at that velocity is refused without recording undo.
    pub fn set_selected_notes_velocity(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        velocity: u8,
    ) -> bool {
        if note_indexes.is_empty() || !(1..=127).contains(&velocity) {
            return false;
        }
        let mut matched = 0usize;
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            matched = selected.len();
            if selected.is_empty() {
                return false;
            }
            let mut changed = 0usize;
            for &storage in &selected {
                if notes[storage].velocity != velocity {
                    notes[storage].velocity = velocity;
                    changed += 1;
                }
            }
            changed > 0
        });
        applied && matched > 0
    }


    /// Apply deterministic seeded timing and velocity humanization to the
    /// selected notes of `track_id` only, in one undo step. Each selected
    /// note receives a timing offset in `[-max_timing_samples, +max_timing_samples]`
    /// (start clamped to zero) and a velocity delta in
    /// `[-velocity_range, +velocity_range]` (velocity clamped to 1..=127),
    /// drawn from an LCG seeded with `seed.max(1)`. Unselected notes and
    /// other tracks are untouched. Returns the number of notes that actually
    /// changed: zero records no undo (including a zero/zero request).
    pub fn humanize_selected_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        max_timing_samples: u64,
        velocity_range: u8,
        seed: u64,
    ) -> usize {
        if note_indexes.is_empty()
            || max_timing_samples > 4_000_000
            || velocity_range > 127
            || (max_timing_samples == 0 && velocity_range == 0)
        {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut state = seed.max(1);
            let mut edits = Vec::with_capacity(selected.len());
            for &storage in &selected {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let unit = ((state >> 33) as f64 / (u32::MAX as f64)) * 2.0 - 1.0;
                let timing_delta = (unit * max_timing_samples as f64).round() as i128;
                let raw_start = notes[storage].start_sample as i128 + timing_delta;
                let new_start = raw_start.clamp(0, u64::MAX as i128) as u64;
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let velocity_magnitude =
                    ((state >> 33) % (u64::from(velocity_range) + 1)) as i16;
                let velocity_delta = if state & 1 == 0 {
                    velocity_magnitude
                } else {
                    -velocity_magnitude
                };
                let new_velocity =
                    (i16::from(notes[storage].velocity) + velocity_delta).clamp(1, 127) as u8;
                edits.push((storage, new_start, new_velocity));
            }
            let mut local_changed = 0usize;
            for (storage, new_start, new_velocity) in edits {
                let note = &mut notes[storage];
                let mut note_changed = false;
                if note.start_sample != new_start {
                    note.start_sample = new_start;
                    note_changed = true;
                }
                if note.velocity != new_velocity {
                    note.velocity = new_velocity;
                    note_changed = true;
                }
                if note_changed {
                    local_changed += 1;
                }
            }
            changed.set(local_changed);
            local_changed > 0
        });
        if applied {
            changed.get()
        } else {
            0
        }
    }


    /// Snap the start of every selected note of `track_id` to the nearest
    /// multiple of `grid_samples` (round half up), in one undo step. Starts
    /// never move below zero; unselected notes and other tracks are
    /// untouched. Returns the number of changed notes: zero (and no undo)
    /// for a zero grid, an empty/resolved-empty selection, or notes already
    /// on the grid.
    pub fn quantize_selected_notes_starts(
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
            let grid = u128::from(grid_samples);
            let mut edits = Vec::with_capacity(selected.len());
            for &storage in &selected {
                let start = u128::from(notes[storage].start_sample);
                let snapped = ((start + grid / 2) / grid) * grid;
                let snapped = u64::try_from(snapped.min(u128::from(u64::MAX))).unwrap_or(u64::MAX);
                edits.push((storage, snapped));
            }
            let mut local_changed = 0usize;
            for (storage, snapped) in edits {
                if notes[storage].start_sample != snapped {
                    notes[storage].start_sample = snapped;
                    local_changed += 1;
                }
            }
            changed.set(local_changed);
            local_changed > 0
        });
        if applied {
            changed.get()
        } else {
            0
        }
    }

    /// Snap the end of every selected note of `track_id` to the nearest
    /// multiple of `grid_samples` (round half up) while keeping at least
    /// `min_length_samples` from the note's start, in one undo step. Ends
    /// never move before the start; invalid inputs (zero grid or zero
    /// minimum length), empty/resolved-empty selections, and already-on-grid
    /// selections record no undo. Returns the number of changed notes.
    pub fn quantize_selected_notes_ends(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        grid_samples: u64,
        min_length_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || grid_samples == 0 || min_length_samples == 0 {
            return 0;
        }
        let changed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let grid = u128::from(grid_samples);
            let mut edits = Vec::with_capacity(selected.len());
            for &storage in &selected {
                let note = &notes[storage];
                let Some(end) = note.start_sample.checked_add(note.length_samples) else {
                    return false;
                };
                let Some(floor_end) = note.start_sample.checked_add(min_length_samples) else {
                    return false;
                };
                let snapped = ((u128::from(end) + grid / 2) / grid) * grid;
                let snapped = u128::from(floor_end).max(snapped);
                let snapped = u64::try_from(snapped.min(u128::from(u64::MAX))).unwrap_or(u64::MAX);
                let length = snapped.saturating_sub(note.start_sample);
                edits.push((storage, length));
            }
            let mut local_changed = 0usize;
            for (storage, length) in edits {
                if notes[storage].length_samples != length {
                    notes[storage].length_samples = length;
                    local_changed += 1;
                }
            }
            changed.set(local_changed);
            local_changed > 0
        });
        if applied {
            changed.get()
        } else {
            0
        }
    }


    /// Duplicate every selected note of `track_id` at a later time by
    /// `offset_samples`, keeping each copy's pitch, velocity, length and
    /// authoring metadata, in one undo step. Unselected notes and other
    /// tracks are untouched. Returns the number of copies added: zero (and
    /// no undo) for a zero offset, an empty/resolved-empty selection, a
    /// start overflow, or when the copy would exceed the note limit.
    pub fn duplicate_selected_notes(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        offset_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || offset_samples == 0 {
            return 0;
        }
        let added = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.is_empty() {
                return false;
            }
            let mut copies = Vec::with_capacity(selected.len());
            for storage in selected {
                let Some(start) = notes[storage].start_sample.checked_add(offset_samples) else {
                    return false;
                };
                let mut copy = notes[storage].clone();
                copy.start_sample = start;
                if copy.validate().is_err() {
                    return false;
                }
                copies.push(copy);
            }
            if notes.len() + copies.len() > 100_000 {
                return false;
            }
            added.set(copies.len());
            notes.extend(copies);
            true
        });
        if applied {
            added.get()
        } else {
            0
        }
    }


    /// Trim same-pitch overlapping notes among the selected notes of
    /// `track_id`: within each pitch group sorted by start, an earlier note
    /// that extends past the next note's start is shortened to that gap
    /// (never below `min_length_samples`). Unselected notes and other tracks
    /// are untouched. Returns the number of trimmed notes: zero (and no undo)
    /// for a zero minimum, fewer than two resolved notes, or no overlaps.
    pub fn trim_selected_note_overlaps(
        &self,
        track_id: u32,
        note_indexes: &[usize],
        min_length_samples: u64,
    ) -> usize {
        if note_indexes.is_empty() || min_length_samples == 0 {
            return 0;
        }
        let trimmed = std::cell::Cell::new(0usize);
        let applied = self.mutate_midi_note_contracts(true, |notes| {
            let selected = Self::canonical_selected_track_notes(notes, track_id, note_indexes);
            if selected.len() < 2 {
                return false;
            }
            let mut groups: std::collections::HashMap<u8, Vec<usize>> =
                std::collections::HashMap::new();
            for storage in selected {
                groups.entry(notes[storage].pitch).or_default().push(storage);
            }
            let mut changes: Vec<(usize, u64)> = Vec::new();
            for group in groups.values_mut() {
                group.sort_by_key(|&storage| (notes[storage].start_sample, storage));
                for pair in group.windows(2) {
                    let (earlier, later) = (pair[0], pair[1]);
                    let earlier_start = notes[earlier].start_sample;
                    let next_start = notes[later].start_sample;
                    if earlier_start >= next_start {
                        continue;
                    }
                    let max_length = (next_start - earlier_start).max(min_length_samples);
                    if notes[earlier].length_samples > max_length {
                        changes.push((earlier, max_length));
                    }
                }
            }
            if changes.is_empty() {
                return false;
            }
            changes.sort_unstable_by_key(|&(storage, _)| storage);
            changes.dedup_by_key(|entry| entry.0);
            let mut local = 0usize;
            for (storage, length) in changes {
                if notes[storage].length_samples != length {
                    notes[storage].length_samples = length;
                    local += 1;
                }
            }
            trimmed.set(local);
            local > 0
        });
        if applied {
            trimmed.get()
        } else {
            0
        }
    }

}
