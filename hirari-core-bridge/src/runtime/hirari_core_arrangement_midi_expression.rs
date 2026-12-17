use crate::mpe::{NoteExpressionParameter, NoteExpressionPoint};

/// A note-expression curve parameter the project stores: the three MPE
/// parameters (pitch, pressure, timbre) or a MIDI controller `0..=127`.
fn note_expression_parameter_valid(parameter: NoteExpressionParameter) -> bool {
    match parameter {
        NoteExpressionParameter::Pitch
        | NoteExpressionParameter::Pressure
        | NoteExpressionParameter::Timbre => true,
        NoteExpressionParameter::Controller(controller) => controller < 128,
    }
}

/// The JSON tag of one curve parameter (`"pitch"`, `"pressure"`,
/// `"timbre"` or `"controller:N"`).
fn note_expression_parameter_tag(parameter: NoteExpressionParameter) -> String {
    match parameter {
        NoteExpressionParameter::Pitch => "pitch".to_owned(),
        NoteExpressionParameter::Pressure => "pressure".to_owned(),
        NoteExpressionParameter::Timbre => "timbre".to_owned(),
        NoteExpressionParameter::Controller(controller) => format!("controller:{controller}"),
    }
}

impl HirariCore {
    /// Sets one per-note expression curve (Pitch, Pressure, Timbre or a
    /// MIDI controller `0..=127`) on the note at `start_sample` with
    /// `pitch` on `track_id`. Points are offsets from the note start in
    /// samples, inside the note, with normalized `-1.0..=1.0` values and
    /// strictly increasing offsets. An empty curve removes the parameter;
    /// other parameters stay. One undo step; a refusal leaves every note
    /// untouched. Playback ignores note expression in v1 (declared):
    /// it is project authorship that round-trips with save and reload.
    pub fn set_midi_note_expression(
        &self,
        track_id: u32,
        start_sample: u64,
        pitch: u8,
        parameter: NoteExpressionParameter,
        points: Vec<NoteExpressionPoint>,
    ) -> bool {
        if track_id == 0 || pitch > 127 || !note_expression_parameter_valid(parameter) {
            return false;
        }
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id && note.start_sample == start_sample && note.pitch == pitch
            }) else {
                return false;
            };
            if !points.is_empty()
                && (points.len() > 1_000_000
                    || points.iter().any(|point| {
                        !point.value.is_finite()
                            || !(-1.0..=1.0).contains(&point.value)
                            || point.offset_samples > note.length_samples
                    })
                    || !points
                        .windows(2)
                        .all(|pair| pair[0].offset_samples < pair[1].offset_samples))
            {
                return false;
            }
            let Some(index) = note
                .note_expression
                .iter()
                .position(|(existing, _)| *existing == parameter)
            else {
                if points.is_empty() {
                    return false;
                }
                if note.note_expression.len() >= 256 {
                    return false;
                }
                note.note_expression.push((parameter, points));
                note.note_expression
                    .sort_by(|left, right| left.0.cmp(&right.0));
                return true;
            };
            if points.is_empty() {
                note.note_expression.remove(index);
            } else if note.note_expression[index].1 == points {
                return false;
            } else {
                note.note_expression[index].1 = points;
            }
            true
        })
    }

    /// Removes every expression curve from the note at `start_sample`
    /// with `pitch` on `track_id` as one undo step.
    pub fn clear_midi_note_expression(&self, track_id: u32, start_sample: u64, pitch: u8) -> bool {
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id && note.start_sample == start_sample && note.pitch == pitch
            }) else {
                return false;
            };
            if note.note_expression.is_empty() {
                return false;
            }
            note.note_expression.clear();
            true
        })
    }

    /// The note's expression curves as JSON, one entry per parameter in
    /// parameter order: `[{"parameter":"pitch","points":[{"offset_samples":
    /// 0,"value":0.5}]}]` (`"controller:N"` for a MIDI controller curve).
    /// A missing note or a note without curves reads as `[]`.
    pub fn midi_note_expression_json(&self, track_id: u32, start_sample: u64, pitch: u8) -> String {
        let curves = self
            .scheduled_midi_notes
            .lock()
            .ok()
            .and_then(|notes| {
                notes
                    .iter()
                    .find(|note| {
                        note.track_id == track_id
                            && note.start_sample == start_sample
                            && note.pitch == pitch
                    })
                    .map(|note| note.note_expression.clone())
            })
            .unwrap_or_default();
        let curves: Vec<serde_json::Value> = curves
            .iter()
            .map(|(parameter, points)| {
                let points: Vec<serde_json::Value> = points
                    .iter()
                    .map(|point| {
                        serde_json::json!({
                            "offset_samples": point.offset_samples,
                            "value": point.value,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "parameter": note_expression_parameter_tag(*parameter),
                    "points": points,
                })
            })
            .collect();
        serde_json::to_string(&curves).unwrap_or_else(|_| "[]".to_owned())
    }
}
