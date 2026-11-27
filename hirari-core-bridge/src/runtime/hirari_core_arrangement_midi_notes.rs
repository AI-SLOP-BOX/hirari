#[derive(Clone, Copy)]
enum MidiRangeOperation {
    Remove,
    Transpose,
    Move,
}

struct MidiRangeEditSummary {
    matched: usize,
    changed: bool,
}

enum MidiRangeEditError {
    InvalidRange,
    InvalidTranspose,
    NoMatch,
    TransposeOutOfRange,
    MoveBeforeZero,
    MoveOverflow,
    StateUnavailable,
    Rejected,
}

impl HirariCore {
    pub fn clear_midi_notes(&self) {
        let _ = self.clear_midi_notes_checked();
    }

    pub fn clear_midi_notes_diagnostic_json(&self) -> String {
        if self.engine_none() {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if self.clear_midi_notes_checked() {
            "{\"ok\":true,\"operation\":\"clear_midi_notes\"}".to_owned()
        } else {
            serde_json::json!({
                "ok": false,
                "code": "midi_clear_rejected",
                "retryable": true,
            })
            .to_string()
        }
    }

    /// Applies a range edit to the locked authoring snapshot and publishes the
    /// complete contracts once. Moving or transposing a note therefore carries
    /// its lyric and articulation into the new identity, and native undo can
    /// restore the exact prior authoring state.
    fn edit_midi_note_range(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        operation: MidiRangeOperation,
        amount: i64,
    ) -> Result<MidiRangeEditSummary, MidiRangeEditError> {
        let Some(engine) = self.engine_opt() else {
            return Err(MidiRangeEditError::StateUnavailable);
        };
        if track_id == 0 || start_sample >= end_sample {
            return Err(MidiRangeEditError::InvalidRange);
        }
        if matches!(operation, MidiRangeOperation::Transpose) && !(-127..=127).contains(&amount) {
            return Err(MidiRangeEditError::InvalidTranspose);
        }
        let Ok(mut pending) = self.midi_note_transaction_before.lock() else {
            return Err(MidiRangeEditError::StateUnavailable);
        };
        let Ok(mut metadata) = self.scheduled_midi_notes.lock() else {
            return Err(MidiRangeEditError::StateUnavailable);
        };
        let Ok(mut rates) = self.midi_vibrato_rates.lock() else {
            return Err(MidiRangeEditError::StateUnavailable);
        };
        let Ok(mut history) = self.midi_lyric_history.lock() else {
            return Err(MidiRangeEditError::StateUnavailable);
        };
        crate::ensure_midi_transaction_baseline(engine, &mut pending, &metadata, &rates);
        let inside_transaction = pending.is_some();

        let overlaps = |note: &crate::project_contracts::MidiNoteContract| {
            note.track_id == track_id
                && note.start_sample < end_sample
                && note.start_sample.saturating_add(note.length_samples) > start_sample
        };
        let matched = metadata.iter().filter(|note| overlaps(note)).count();
        if matched == 0 {
            return Err(MidiRangeEditError::NoMatch);
        }
        let mut next = metadata.clone();
        match operation {
            MidiRangeOperation::Remove => next.retain(|note| !overlaps(note)),
            MidiRangeOperation::Transpose => {
                if next.iter().filter(|note| overlaps(note)).any(|note| {
                    !(0..=127).contains(&(i64::from(note.pitch) + amount))
                }) {
                    return Err(MidiRangeEditError::TransposeOutOfRange);
                }
                for note in next.iter_mut().filter(|note| overlaps(note)) {
                    note.pitch = (i64::from(note.pitch) + amount) as u8;
                }
            }
            MidiRangeOperation::Move => {
                for note in next.iter().filter(|note| overlaps(note)) {
                    let valid = if amount < 0 {
                        note.start_sample.checked_sub(amount.unsigned_abs()).is_some()
                    } else {
                        note.start_sample.checked_add(amount as u64).is_some()
                    };
                    if !valid {
                        return Err(if amount < 0 {
                            MidiRangeEditError::MoveBeforeZero
                        } else {
                            MidiRangeEditError::MoveOverflow
                        });
                    }
                }
                for note in next.iter_mut().filter(|note| overlaps(note)) {
                    note.start_sample = if amount < 0 {
                        note.start_sample - amount.unsigned_abs()
                    } else {
                        note.start_sample + amount as u64
                    };
                }
            }
        }
        let changed = next != *metadata;
        if !changed {
            return Ok(MidiRangeEditSummary { matched, changed });
        }
        if !Self::publish_midi_note_contracts(
            engine,
            next,
            true,
            inside_transaction,
            &mut metadata,
            &mut rates,
            &mut history,
        ) {
            return Err(MidiRangeEditError::Rejected);
        }
        Ok(MidiRangeEditSummary { matched, changed })
    }

    pub fn remove_midi_notes_range_diagnostic_json(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> String {
        if self.engine_none() {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if start_sample >= end_sample {
            return "{\"ok\":false,\"code\":\"invalid_midi_range\",\"retryable\":false}".to_owned();
        }
        match self.edit_midi_note_range(
            track_id,
            start_sample,
            end_sample,
            MidiRangeOperation::Remove,
            0,
        ) {
            Ok(summary) => serde_json::json!({
                "ok": true,
                "operation": "remove_midi_notes_range",
                "track_id": track_id,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "matched": summary.matched,
                "changed": summary.changed,
            })
            .to_string(),
            Err(error) => range_edit_failure(
                "remove_midi_notes_range",
                match error {
                    MidiRangeEditError::InvalidRange => ("invalid_midi_range", false),
                    MidiRangeEditError::NoMatch => ("midi_notes_not_found", false),
                    MidiRangeEditError::StateUnavailable => ("midi_state_unavailable", true),
                    _ => ("midi_remove_rejected", true),
                },
            ),
        }
    }

    pub fn transpose_midi_notes_range_diagnostic_json(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        semitones: i32,
    ) -> String {
        if self.engine_none() {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if track_id == 0 || start_sample >= end_sample || !(-127..=127).contains(&semitones) {
            return "{\"ok\":false,\"code\":\"invalid_midi_transpose\",\"retryable\":false}"
                .to_owned();
        }
        match self.edit_midi_note_range(
            track_id,
            start_sample,
            end_sample,
            MidiRangeOperation::Transpose,
            i64::from(semitones),
        ) {
            Ok(summary) => serde_json::json!({
                "ok": true,
                "operation": "transpose_midi_notes_range",
                "track_id": track_id,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "semitones": semitones,
                "matched": summary.matched,
                "changed": summary.changed,
            })
            .to_string(),
            Err(error) => range_edit_failure(
                "transpose_midi_notes_range",
                match error {
                    MidiRangeEditError::InvalidRange | MidiRangeEditError::InvalidTranspose => {
                        ("invalid_midi_transpose", false)
                    }
                    MidiRangeEditError::NoMatch => ("midi_notes_not_found", false),
                    MidiRangeEditError::TransposeOutOfRange => {
                        ("midi_transpose_out_of_range", false)
                    }
                    MidiRangeEditError::StateUnavailable => ("midi_state_unavailable", true),
                    _ => ("midi_transpose_rejected", false),
                },
            ),
        }
    }

    pub fn move_midi_notes_range_diagnostic_json(
        &self,
        track_id: u32,
        start_sample: u64,
        end_sample: u64,
        delta_samples: i64,
    ) -> String {
        if self.engine_none() {
            return "{\"ok\":false,\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        }
        if track_id == 0 || start_sample >= end_sample {
            return "{\"ok\":false,\"code\":\"invalid_midi_move_range\",\"retryable\":false}"
                .to_owned();
        }
        match self.edit_midi_note_range(
            track_id,
            start_sample,
            end_sample,
            MidiRangeOperation::Move,
            delta_samples,
        ) {
            Ok(summary) => serde_json::json!({
                "ok": true,
                "operation": "move_midi_notes_range",
                "track_id": track_id,
                "start_sample": start_sample,
                "end_sample": end_sample,
                "delta_samples": delta_samples,
                "matched": summary.matched,
                "changed": summary.changed,
            })
            .to_string(),
            Err(error) => range_edit_failure(
                "move_midi_notes_range",
                match error {
                    MidiRangeEditError::InvalidRange => ("invalid_midi_move_range", false),
                    MidiRangeEditError::NoMatch => ("midi_notes_not_found", false),
                    MidiRangeEditError::MoveBeforeZero => ("midi_move_before_zero", false),
                    MidiRangeEditError::MoveOverflow => ("midi_move_overflow", false),
                    MidiRangeEditError::StateUnavailable => ("midi_state_unavailable", true),
                    _ => ("midi_move_rejected", false),
                },
            ),
        }
    }
}

fn range_edit_failure(operation: &str, (code, retryable): (&str, bool)) -> String {
    serde_json::json!({
        "ok": false,
        "operation": operation,
        "code": code,
        "retryable": retryable,
    })
    .to_string()
}
